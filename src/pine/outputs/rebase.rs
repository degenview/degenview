//! A run's output on the bars of a chart. A script numbers bars from the first one it ran over and
//! may stop before the last. The chart numbers its own, which by now may start earlier (older
//! history was paged in) or later (the oldest left it), and go on past what the script saw. What
//! draws an output takes its bar `i` for the chart's bar `i`, so it is rebased first.

use crate::pine::compiler::program::VisualOutput;
use crate::pine::outputs::index_is_known;

impl VisualOutput {
    /// This output over `bar_count` bars of which bar `first` is the run's bar 0 (negative when
    /// that one is no longer among them): each value and drawing on the bar it was computed for,
    /// and nothing on the bars the script did not run over.
    pub fn on_bars(self, first: i64, bar_count: usize) -> Self {
        if first == 0 && bar_count == self.bar_count {
            return self;
        }
        // Per-bar values end with the run's last bar, so one that is shorter starts later.
        let run_bars = self.bar_count as i64;
        let place = Place {
            first,
            run_bars,
            bar_count,
        };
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
            mut labels,
            mut boxes,
            linefills,
            mut polylines,
            tables,
            mut candles,
            mut alerts,
            mut strategy,
            behind_chart,
        } = self;
        for plot in &mut plots {
            place.series(&mut plot.values);
            place.series(&mut plot.colors);
        }
        for marker in &mut markers {
            place.series(&mut marker.values);
            place.series(&mut marker.prices);
            place.series(&mut marker.colors);
            place.series(&mut marker.texts);
            place.series(&mut marker.text_colors);
        }
        for arrow in &mut arrows {
            place.series(&mut arrow.values);
            place.series(&mut arrow.up_colors);
            place.series(&mut arrow.down_colors);
        }
        for color in backgrounds.iter_mut().chain(&mut bar_colors) {
            place.series(&mut color.colors);
        }
        for fill in &mut fills {
            place.series(&mut fill.colors);
            place.series(&mut fill.gradients);
        }
        for candle in &mut candles {
            place.series(&mut candle.bars);
        }
        for line in &mut lines {
            place.index(&mut line.x1);
            place.index(&mut line.x2);
        }
        for label in &mut labels {
            place.index(&mut label.x);
        }
        for boxed in &mut boxes {
            place.index(&mut boxed.left);
            place.index(&mut boxed.right);
        }
        for point in polylines
            .iter_mut()
            .flat_map(|polyline| &mut polyline.points)
        {
            place.index(&mut point.index);
        }
        alerts.retain_mut(|alert| place.bar(&mut alert.bar));
        if let Some(report) = &mut strategy {
            // A trade is drawn from its entry: one whose entry bar is gone is not. The equity
            // curve is the report's, which reads the run's own output.
            report.trades.retain_mut(|trade| {
                place.bar(&mut trade.entry_bar) && place.bar(&mut trade.exit_bar)
            });
            report
                .open_trades
                .retain_mut(|trade| place.bar(&mut trade.entry_bar));
        }
        Self {
            overlay,
            bar_count,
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
            strategy,
            behind_chart,
        }
    }
}

/// Where the run's bars lie among the chart's.
struct Place {
    first: i64,
    run_bars: i64,
    bar_count: usize,
}

impl Place {
    /// `values`, the last of which is the run's last bar, as one value for each of the chart's.
    /// An output that keeps none (no colours of its own, say) keeps none.
    fn series<T: Clone + Default>(&self, values: &mut Vec<T>) {
        if values.is_empty() {
            return;
        }
        let start = self.first + self.run_bars - values.len() as i64;
        let mut placed = vec![T::default(); self.bar_count];
        for (index, value) in std::mem::take(values).into_iter().enumerate() {
            let bar = usize::try_from(start + index as i64).ok();
            if let Some(slot) = bar.and_then(|bar| placed.get_mut(bar)) {
                *slot = value;
            }
        }
        *values = placed;
    }

    /// A drawing's bar index, which may lie off either end; a missing one stays missing.
    fn index(&self, index: &mut i64) {
        if index_is_known(*index) {
            *index = index.saturating_add(self.first);
        }
    }

    /// Moves a bar number that cannot lie before the first bar; `false` when it would.
    fn bar(&self, bar: &mut usize) -> bool {
        match usize::try_from(*bar as i64 + self.first) {
            Ok(moved) => {
                *bar = moved;
                true
            }
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine::builtins::alert::frequency::AlertFrequency;
    use crate::pine::outputs::{
        ColorOutput, MISSING_INDEX, PolylineOutput, PolylinePoint, style_overrides::StyleOverrides,
    };
    use crate::pine::runtime::state::AlertEvent;
    use crate::pine::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};

    fn background(colors: Vec<Option<u32>>) -> ColorOutput {
        ColorOutput {
            id: 0,
            title: None,
            colors,
            offset: 0,
            show_last: None,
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
            force_overlay: false,
        }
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
            .on_bars(2, 7);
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
        let trimmed = run.on_bars(-1, 2);
        assert_eq!(trimmed.backgrounds[0].colors, [Some(2), Some(3)]);
        assert_eq!(trimmed.polylines[0].points[0].index, 0);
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
            bar,
            time: 0,
            message: String::new(),
            frequency: AlertFrequency::OncePerBar,
            is_realtime: false,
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
                chart: crate::model::ChartKind::Standard,
            }),
            ..VisualOutput::default()
        };
        let moved = run.on_bars(-2, 3);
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
}
