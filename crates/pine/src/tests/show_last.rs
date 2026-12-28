//! `show_last` on plots, fills, markers and colours: what is drawn, as TradingView draws it (probed
//! 2026-12-24 on BINANCE:BTCUSDT 1h).

use super::language::bars;
use crate::compiler::program::{SymbolInfo, VisualOutput};
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use crate::syntax::token::Limits;
use std::collections::HashMap;

const BARS: usize = 10;

fn output(body: &str) -> VisualOutput {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let warned = |d: &crate::Diagnostic| d.message.contains("`show_last`");
    assert!(
        !program.diagnostics.iter().any(warned),
        "{:?}",
        program.diagnostics
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(BARS)).expect("the script runs");
    session.output()
}

/// The bars plot `index` draws, and the values each comes from (the script plots `bar_index`).
fn drawn(output: &VisualOutput, index: usize) -> Vec<(usize, f64)> {
    let plot = &output.plots[index];
    (0..plot.values.len())
        .filter_map(|bar| Some((bar, plot.drawn_value(bar)?)))
        .collect()
}

/// The same past the last bar.
fn past(output: &VisualOutput, index: usize) -> Vec<(usize, f64)> {
    let plot = &output.plots[index];
    (0..plot.ahead.values.len())
        .map(|past| BARS + past)
        .filter(|&at| plot.draws(at))
        .filter_map(|at| Some((at, plot.ahead.values[at - BARS]?)))
        .collect()
}

#[test]
fn a_plot_draws_its_last_bars_and_keeps_every_value() {
    let output = output(
        "plot(bar_index, show_last = 3)\n\
         plot(bar_index, \"by position\", color.red, 1, plot.style_line, false, 0, 0, false, true, 2)\n\
         plot(bar_index, show_last = 100)",
    );
    assert_eq!(drawn(&output, 0), [(7, 7.0), (8, 8.0), (9, 9.0)]);
    assert_eq!(drawn(&output, 1), [(8, 8.0), (9, 9.0)]);
    assert_eq!(drawn(&output, 2).len(), BARS);
    // The hidden values stay: a `fill()` spans them and the price scale reaches them.
    assert_eq!(output.plots[0].values.iter().flatten().count(), BARS);
}

#[test]
fn show_last_counts_the_bars_computed_on_before_offset_moves_them() {
    let output = output(
        "plot(bar_index, offset = -4, show_last = 3)\n\
         plot(bar_index, offset = 2, show_last = 5)\n\
         plot(bar_index, offset = 5, show_last = 3)",
    );
    // The values of bars 7 to 9, four bars earlier.
    assert_eq!(drawn(&output, 0), [(3, 7.0), (4, 8.0), (5, 9.0)]);
    // Those of bars 5 to 9, two later: the last two fall past the newest bar.
    assert_eq!(drawn(&output, 1), [(7, 5.0), (8, 6.0), (9, 7.0)]);
    assert_eq!(past(&output, 1), [(10, 8.0), (11, 9.0)]);
    // All of them fall past it.
    assert_eq!(drawn(&output, 2), []);
    assert_eq!(past(&output, 2), [(12, 7.0), (13, 8.0), (14, 9.0)]);
}

#[test]
fn a_fill_counts_chart_bars_whatever_its_plots_show_and_shift() {
    let output = output(
        "a = plot(bar_index, show_last = 2)\n\
         b = plot(bar_index + 1, offset = -4)\n\
         fill(a, b, color.red)\n\
         fill(a, b, color.red, show_last = 3)\n\
         fill(a, b, color.red, \"by position\", true, 4)",
    );
    let filled = |index: usize| -> Vec<usize> {
        let fill = &output.fills[index];
        (0..BARS).filter(|&bar| fill.draws(bar)).collect()
    };
    assert_eq!(filled(0).len(), BARS);
    assert_eq!(filled(1), [7, 8, 9]);
    assert_eq!(filled(2), [6, 7, 8, 9]);
}

#[test]
fn markers_and_background_pick_their_bars_before_offset_and_bar_colors_after() {
    let output = output(
        "plotshape(true, offset = -4, show_last = 3)\n\
         bgcolor(color.red, offset = -4, show_last = 3)\n\
         barcolor(color.red, offset = -4, show_last = 9)\n\
         barcolor(color.red, offset = -4, show_last = 3)\n\
         barcolor(color.red, offset = 2, show_last = 3)",
    );
    let coloured = |colors: &[Option<u32>]| -> Vec<usize> {
        (0..BARS).filter(|&bar| colors[bar].is_some()).collect()
    };
    let marked: Vec<usize> = (0..BARS)
        .filter(|&bar| output.markers[0].values[bar])
        .collect();
    assert_eq!(marked, [3, 4, 5]);
    assert_eq!(coloured(&output.backgrounds[0].colors), [3, 4, 5]);
    // The last 9 - 4 = 5 bars of the chart, of which the shifted colours reach only bar 5.
    assert_eq!(coloured(&output.bar_colors[0].colors), [5]);
    assert!(coloured(&output.bar_colors[1].colors).is_empty());
    // The last 3 + 2 = 5 bars.
    assert_eq!(coloured(&output.bar_colors[2].colors), [5, 6, 7, 8, 9]);
}
