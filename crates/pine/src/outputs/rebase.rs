//! A run's output on the bars of a chart. A script numbers bars from the first one it ran over and
//! may stop before the last. The chart numbers its own, which by now may start earlier (older
//! history was paged in) or later (the oldest left it), have others among them (a gap was filled, a
//! price-based type cut its bars again) and go on past what the script saw. What draws an output
//! takes its bar `i` for the chart's bar `i`, so it is rebased first.

use crate::compiler::program::VisualOutput;
use crate::outputs::index_is_known;
use degenview_market_core::Kline;
use std::cmp::Ordering;

/// Where the bars a script ran over lie among a chart's bars, told by open time.
#[derive(Clone, Debug, PartialEq)]
pub struct BarMap {
    /// The bars both have, as stretches that are consecutive in each, in order. Never empty.
    shared: Vec<Stretch>,
    /// How many bars the chart has.
    bar_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Stretch {
    run: usize,
    chart: usize,
    len: usize,
}

impl BarMap {
    /// Matches the bars a script `ran` over to those of the `chart`, both oldest first. `None`
    /// when they share none: nothing of what was computed is of this chart.
    pub fn new(ran: &[Kline], chart: &[Kline]) -> Option<Self> {
        let mut shared: Vec<Stretch> = Vec::new();
        let (mut run, mut at) = (0, 0);
        while let (Some(ran_bar), Some(chart_bar)) = (ran.get(run), chart.get(at)) {
            match ran_bar.open_time.cmp(&chart_bar.open_time) {
                Ordering::Less => run += 1,
                Ordering::Greater => at += 1,
                Ordering::Equal => {
                    match shared.last_mut() {
                        Some(last) if last.run + last.len == run && last.chart + last.len == at => {
                            last.len += 1;
                        }
                        _ => shared.push(Stretch {
                            run,
                            chart: at,
                            len: 1,
                        }),
                    }
                    run += 1;
                    at += 1;
                }
            }
        }
        (!shared.is_empty()).then_some(Self {
            shared,
            bar_count: chart.len(),
        })
    }

    /// Whether the first `run_bars` bars of the run are all of the chart's, each in its place.
    fn is_identity(&self, run_bars: usize) -> bool {
        let first = self.shared[0];
        run_bars == self.bar_count && first.run == 0 && first.chart == 0 && first.len >= run_bars
    }

    /// The stretches that start at or before the run's bar `index`.
    fn started_by(&self, index: i64) -> usize {
        self.shared
            .partition_point(|stretch| stretch.run as i64 <= index)
    }

    /// The chart bar that is the run's bar `run`, if the chart has it.
    fn shared_bar(&self, run: usize) -> Option<usize> {
        let stretch = self.shared[..self.started_by(run as i64)].last()?;
        let into = run - stretch.run;
        (into < stretch.len).then_some(stretch.chart + into)
    }

    /// Where on the chart's bar numbers the run's bar `index` falls. One the chart does not have
    /// (off an end, or gone from between others) is counted on from the shared bar before it, or
    /// back from the first, and never past the next shared one.
    fn position(&self, index: i64) -> i64 {
        let after = self.started_by(index);
        let from = self.shared[after.saturating_sub(1)];
        let position = index.saturating_add(from.chart as i64 - from.run as i64);
        self.shared
            .get(after)
            .map_or(position, |next| position.min(next.chart as i64))
    }

    /// `values`, the last of which is the run's last bar (as the renderer reads a series, however
    /// long it is), as one value for each of the chart's. An output that keeps none (no colours of its own, say) keeps none.
    fn series<T: Clone + Default>(&self, values: &mut Vec<T>, run_bars: usize) {
        if values.is_empty() {
            return;
        }
        let start = run_bars as i64 - values.len() as i64;
        let mut placed = vec![T::default(); self.bar_count];
        for (index, value) in std::mem::take(values).into_iter().enumerate() {
            let run = usize::try_from(start + index as i64).ok();
            if let Some(bar) = run.and_then(|run| self.shared_bar(run)) {
                placed[bar] = value;
            }
        }
        *values = placed;
    }

    /// Where `show_last` starts drawing, as a position on the chart's bars.
    fn drawn_from(&self, from: &mut usize) {
        if *from > 0 {
            *from = self.position(*from as i64).max(0) as usize;
        }
    }

    /// [`Self::series`] for one that runs on past the run's last bar: what the chart has bars for
    /// by now moves onto them, and the rest stays past its last.
    fn series_ahead<T: Clone + Default>(
        &self,
        values: &mut Vec<T>,
        ahead: &mut Vec<T>,
        run_bars: usize,
    ) {
        self.series(values, run_bars);
        for (index, value) in std::mem::take(ahead).into_iter().enumerate() {
            let Ok(bar) = usize::try_from(self.position((run_bars + index) as i64)) else {
                continue;
            };
            match bar.checked_sub(self.bar_count) {
                Some(past) => {
                    if ahead.len() <= past {
                        ahead.resize_with(past + 1, T::default);
                    }
                    ahead[past] = value;
                }
                None => {
                    if let Some(slot) = values.get_mut(bar) {
                        *slot = value;
                    }
                }
            }
        }
    }

    /// A drawing's bar index, which may lie off either end; a missing one stays missing.
    fn index(&self, index: &mut i64) {
        if index_is_known(*index) {
            *index = self.position(*index);
        }
    }

    /// Moves a bar number that cannot lie before the first bar; `false` when it would.
    fn bar(&self, bar: &mut usize) -> bool {
        match usize::try_from(self.position(*bar as i64)) {
            Ok(moved) => {
                *bar = moved;
                true
            }
            Err(_) => false,
        }
    }
}

impl VisualOutput {
    /// This output on the chart's bars as `map` finds the run's among them: each value and drawing
    /// on the bar it was computed for, and nothing on the bars the script did not run over.
    pub fn on_bars(self, map: &BarMap) -> Self {
        let run_bars = self.bar_count;
        if map.is_identity(run_bars) {
            return self;
        }
        // Every field is named, so a new one cannot be left on the run's bar numbers.
        let Self {
            overlay,
            bar_count: _,
            mut plots,
            hlines,
            mut markers,
            mut arrows,
            mut backgrounds,
            mut bar_colors,
            mut fills,
            mut lines,
            mut vertical_lines,
            mut labels,
            screen_labels,
            mut boxes,
            linefills,
            mut polylines,
            tables,
            mut candles,
            mut alerts,
            mut strategy,
            behind_chart,
            scale_none,
            format,
            precision,
            declared_bounds,
        } = self;
        for plot in &mut plots {
            map.series_ahead(&mut plot.values, &mut plot.ahead.values, run_bars);
            map.series_ahead(&mut plot.colors, &mut plot.ahead.colors, run_bars);
            map.drawn_from(&mut plot.drawn_from);
        }
        for marker in &mut markers {
            let ahead = &mut marker.ahead;
            map.series_ahead(&mut marker.values, &mut ahead.values, run_bars);
            map.series_ahead(&mut marker.prices, &mut ahead.prices, run_bars);
            map.series_ahead(&mut marker.colors, &mut ahead.colors, run_bars);
            map.series_ahead(&mut marker.texts, &mut ahead.texts, run_bars);
            map.series_ahead(&mut marker.text_colors, &mut ahead.text_colors, run_bars);
        }
        for arrow in &mut arrows {
            let ahead = &mut arrow.ahead;
            map.series_ahead(&mut arrow.values, &mut ahead.values, run_bars);
            map.series_ahead(&mut arrow.up_colors, &mut ahead.up_colors, run_bars);
            map.series_ahead(&mut arrow.down_colors, &mut ahead.down_colors, run_bars);
        }
        for color in backgrounds.iter_mut().chain(&mut bar_colors) {
            map.series_ahead(&mut color.colors, &mut color.ahead, run_bars);
        }
        for fill in &mut fills {
            map.series_ahead(&mut fill.colors, &mut fill.ahead.colors, run_bars);
            map.series_ahead(&mut fill.gradients, &mut fill.ahead.gradients, run_bars);
            map.drawn_from(&mut fill.drawn_from);
        }
        for candle in &mut candles {
            map.series(&mut candle.bars, run_bars);
        }
        for line in &mut lines {
            map.index(&mut line.x1);
            map.index(&mut line.x2);
        }
        for line in &mut vertical_lines {
            map.index(&mut line.x);
        }
        for label in &mut labels {
            map.index(&mut label.x);
        }
        for boxed in &mut boxes {
            map.index(&mut boxed.left);
            map.index(&mut boxed.right);
        }
        for point in polylines
            .iter_mut()
            .flat_map(|polyline| &mut polyline.points)
        {
            map.index(&mut point.index);
        }
        alerts.retain_mut(|alert| map.bar(&mut alert.bar));
        if let Some(report) = &mut strategy {
            // A trade is drawn from its entry: one whose entry bar is gone is not. The equity
            // curve is the report's, which reads the run's own output.
            report
                .trades
                .retain_mut(|trade| map.bar(&mut trade.entry_bar) && map.bar(&mut trade.exit_bar));
            report
                .open_trades
                .retain_mut(|trade| map.bar(&mut trade.entry_bar));
        }
        Self {
            overlay,
            bar_count: map.bar_count,
            plots,
            hlines,
            markers,
            arrows,
            backgrounds,
            bar_colors,
            fills,
            lines,
            vertical_lines,
            labels,
            screen_labels,
            boxes,
            linefills,
            polylines,
            tables,
            candles,
            alerts,
            strategy,
            behind_chart,
            scale_none,
            format,
            precision,
            declared_bounds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::alert::frequency::AlertFrequency;
    use crate::outputs::{
        ColorOutput, MISSING_INDEX, PolylineOutput, PolylinePoint, style_overrides::StyleOverrides,
    };
    use crate::runtime::state::AlertEvent;
    use crate::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};

    /// Bars opening at `times`.
    fn bars(times: impl IntoIterator<Item = i64>) -> Vec<Kline> {
        times
            .into_iter()
            .map(|open_time| Kline {
                open_time,
                close_time: open_time + 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect()
    }

    fn map(ran: &[i64], chart: &[i64]) -> BarMap {
        BarMap::new(&bars(ran.iter().copied()), &bars(chart.iter().copied())).expect("shared bars")
    }

    fn background(colors: Vec<Option<u32>>) -> ColorOutput {
        ColorOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            colors,
            offset: 0,
            show_last: None,
            editable: true,
        }
    }

    fn polyline(indexes: [i64; 2]) -> PolylineOutput {
        PolylineOutput {
            id: 0,
            points: indexes
                .map(|index| PolylinePoint { index, price: 1.0 })
                .into(),
            closed: false,
            line_color: None,
            fill_color: None,
            style: Default::default(),
            width: 1,
            curved: false,
            time_anchored: false,
            force_overlay: false,
        }
    }

    #[test]
    fn show_last_keeps_starting_on_the_same_bar() {
        let moved = |ran: &[i64], chart: &[i64], mut from| {
            map(ran, chart).drawn_from(&mut from);
            from
        };
        // The chart has older bars in front and newer ones the script has not run on.
        assert_eq!(moved(&[2, 3, 4], &[0, 1, 2, 3, 4, 5, 6], 1), 3);
        // Older bars have left the chart, among them some that were drawn.
        assert_eq!(moved(&[0, 1, 2, 3], &[2, 3], 1), 0);
        // Past the last bar the script ran on, and one with nothing hidden.
        assert_eq!(moved(&[0, 1, 2], &[0, 1, 2, 3], 5), 5);
        assert_eq!(moved(&[2, 3], &[0, 1, 2, 3], 0), 0);
    }

    #[test]
    fn values_and_drawings_move_with_their_bars() {
        let run = VisualOutput {
            bar_count: 3,
            backgrounds: vec![
                background(vec![Some(1), Some(2), Some(3)]),
                // Shorter than the run: it starts later, and still ends on the last bar.
                background(vec![Some(9)]),
                background(Vec::new()),
            ],
            polylines: vec![polyline([1, MISSING_INDEX])],
            ..VisualOutput::default()
        };
        let moved = StyleOverrides::new(Default::default())
            .apply(&run)
            .on_bars(&map(&[2, 3, 4], &[0, 1, 2, 3, 4, 5, 6]));
        assert_eq!(moved.bar_count, 7);
        let on = |colors: &[(usize, u32)]| {
            let mut expected = vec![None; 7];
            for (bar, color) in colors {
                expected[*bar] = Some(*color);
            }
            expected
        };
        assert_eq!(moved.backgrounds[0].colors, on(&[(2, 1), (3, 2), (4, 3)]));
        assert_eq!(moved.backgrounds[1].colors, on(&[(4, 9)]));
        assert!(moved.backgrounds[2].colors.is_empty());
        let indexes: Vec<i64> = moved.polylines[0]
            .points
            .iter()
            .map(|point| point.index)
            .collect();
        assert_eq!(indexes, [3, MISSING_INDEX]);

        // The run's first bar has left the chart.
        let trimmed = run.on_bars(&map(&[2, 3, 4], &[3, 4]));
        assert_eq!(trimmed.backgrounds[0].colors, [Some(2), Some(3)]);
        assert_eq!(trimmed.polylines[0].points[0].index, 0);
    }

    #[test]
    fn bars_that_come_or_go_between_others_move_nothing_else() {
        let run = VisualOutput {
            bar_count: 4,
            backgrounds: vec![background(vec![Some(1), Some(2), Some(3), Some(4)])],
            polylines: vec![polyline([1, 3]), polyline([2, 5])],
            ..VisualOutput::default()
        };
        let points = |output: &VisualOutput, polyline: usize| -> Vec<i64> {
            output.polylines[polyline]
                .points
                .iter()
                .map(|point| point.index)
                .collect()
        };

        // A gap before the run's third bar is filled.
        let filled = run
            .clone()
            .on_bars(&map(&[10, 20, 50, 60], &[10, 20, 30, 40, 50, 60]));
        assert_eq!(
            filled.backgrounds[0].colors,
            [Some(1), Some(2), None, None, Some(3), Some(4)]
        );
        assert_eq!(points(&filled, 0), [1, 5]);
        assert_eq!(
            points(&filled, 1),
            [4, 7],
            "past the end, from the last bar"
        );

        // The run's second and third bars are cut into one other: what they held is gone, and
        // what was drawn from them stays before the bar that came after them.
        let recut = run.on_bars(&map(&[10, 20, 30, 40], &[10, 25, 40]));
        assert_eq!(recut.backgrounds[0].colors, [Some(1), None, Some(4)]);
        assert_eq!(points(&recut, 0), [1, 2]);
        assert_eq!(points(&recut, 1), [2, 4]);
    }

    #[test]
    fn a_series_longer_than_its_run_keeps_its_end() {
        // `bgcolor` in a loop leaves more colours than there are bars.
        let run = VisualOutput {
            bar_count: 2,
            backgrounds: vec![background(vec![Some(1), Some(2), Some(3)])],
            ..VisualOutput::default()
        };
        let moved = run.on_bars(&map(&[10, 20], &[10, 20, 30]));
        assert_eq!(moved.backgrounds[0].colors, [Some(2), Some(3), None]);
    }

    #[test]
    fn where_a_script_draws_holds_on_other_bars_and_with_nothing_drawn() {
        let run = VisualOutput {
            bar_count: 2,
            overlay: true,
            scale_none: true,
            ..VisualOutput::default()
        };
        assert!(run.placement().scale_none && run.placement().overlay);
        assert!(run.on_bars(&map(&[10, 20], &[10, 20, 30])).scale_none);
    }

    #[test]
    fn a_chart_with_none_of_the_runs_bars_has_no_map() {
        assert_eq!(BarMap::new(&bars([1, 3]), &bars([2, 4])), None);
        assert_eq!(BarMap::new(&bars([]), &bars([1])), None);
    }

    #[test]
    fn trades_and_alerts_before_the_first_bar_left_are_gone() {
        let trade = |entry_bar, exit_bar| Trade {
            entry_bar,
            exit_bar,
            ..Trade::default()
        };
        let open = |entry_bar| OpenTrade {
            entry_bar,
            ..OpenTrade::default()
        };
        let alert = |bar| AlertEvent {
            id: 0,
            site: 0,
            kind: degenview_alert_core::PineAlertSignalKind::AlertCall,
            signal_site: 0,
            context: None,
            bar,
            time: 0,
            message: String::new(),
            frequency: AlertFrequency::OncePerBar,
            is_realtime: false,
            close_time: 0,
            is_confirmed: true,
        };
        let run = VisualOutput {
            bar_count: 5,
            alerts: vec![alert(0), alert(4)],
            strategy: Some(StrategyReport {
                settings: StrategySettings::default(),
                trades: vec![trade(0, 3), trade(2, 4)],
                open_trades: vec![open(1), open(3)],
                equity: Vec::new(),
                open_profit: 0.0,
                sharpe_ratio: None,
                buy_and_hold_return: None,
                chart: degenview_bars::ChartKind::Standard,
            }),
            ..VisualOutput::default()
        };
        let moved = run.on_bars(&map(&[0, 1, 2, 3, 4], &[2, 3, 4]));
        assert_eq!(moved.alerts.iter().map(|a| a.bar).collect::<Vec<_>>(), [2]);
        let report = moved.strategy.expect("a strategy");
        let trades: Vec<_> = report
            .trades
            .iter()
            .map(|trade| (trade.entry_bar, trade.exit_bar))
            .collect();
        assert_eq!(trades, [(0, 2)]);
        let opened: Vec<_> = report.open_trades.iter().map(|t| t.entry_bar).collect();
        assert_eq!(opened, [1]);
    }

    #[test]
    fn what_ran_past_the_last_bar_moves_onto_bars_that_have_since_opened() {
        let mut shifted = background(vec![Some(1), Some(2), Some(3)]);
        shifted.ahead = vec![Some(4), Some(5)];
        let run = VisualOutput {
            bar_count: 3,
            backgrounds: vec![shifted],
            ..VisualOutput::default()
        };
        let moved = run.on_bars(&map(&[0, 1, 2], &[0, 1, 2, 3]));
        assert_eq!(
            moved.backgrounds[0].colors,
            [Some(1), Some(2), Some(3), Some(4)]
        );
        assert_eq!(moved.backgrounds[0].ahead, [Some(5)]);
    }
}
