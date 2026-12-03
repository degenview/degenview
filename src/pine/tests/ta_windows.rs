//! `ta.highest`, `ta.lowest`, their `bars` forms, `ta.percentrank`, `ta.rising` and `ta.falling`
//! against a Pine version of their rules, over sources that start late, have holes and have ties.
//! The stress test compares logged TradingView values on short windows. The checks of the first test
//! gave no difference on TradingView (BINANCE:BTCUSDT 1h, 2500 bars, one source at a
//! time to fit the calculation limit, 2026-12-03).

use super::ta_reference::{assert_matches_log, logged_bars, logged_rows, plots};

#[test]
fn windows_over_missing_values_follow_their_rules_over_long_histories() {
    let plotted = plots(include_str!("data/ta-window-rules.pine"), 900);
    let bad = plotted[0].last().copied().flatten();
    let seen = plotted[1].last().copied().flatten();
    assert_eq!(bad, Some(0.0), "differences");
    assert!(seen.is_some_and(|seen| seen > 1_000.0), "seen: {seen:?}");
}

/// The columns of the stress probe at one length `L` (`M` is `L + 1`).
const STRESS_COLUMNS: [&str; 15] = [
    "ta.highest(g, L)",
    "ta.lowest(g, L)",
    "ta.highestbars(g, L)",
    "ta.lowestbars(g, L)",
    "ta.stoch(g, s + 2, s - 3, L)",
    "ta.percentrank(g, L)",
    "ta.rising(g, L) ? 1 : 0",
    "ta.falling(g, L) ? 1 : 0",
    "ta.wma(g, L)",
    "ta.hma(g, M)",
    "ta.cmo(g, L)",
    "ta.mfi(g, L)",
    "ta.mode(g, L)",
    "ta.vwma(g, L)",
    "ta.correlation(g, o, L)",
];

/// BINANCE:BTCUSDT 1D, a source of small integers with ties, negatives and gaps, lengths 1, 2, 3
/// and 8, on every bar (`P`, `Q`) and on irregular bars (`R`, `S`).
#[test]
fn small_windows_over_ties_and_gaps_match_tradingview() {
    let text = include_str!("data/tradingview-stress.log");
    let data = logged_bars(text);
    let blocks: [(char, &str, [usize; 2], bool); 4] = [
        ('P', "true", [1, 2], true),
        ('Q', "true", [3, 8], false),
        (
            'R',
            "(bar_index * bar_index * 3 + bar_index * 5) % 7 < 4",
            [3, 8],
            true,
        ),
        (
            'S',
            "bar_index % 11 == 0 or bar_index % 4 == 1",
            [1, 2],
            false,
        ),
    ];
    for (tag, condition, lengths, totals) in blocks {
        let mut columns: Vec<String> = lengths
            .iter()
            .flat_map(|length| {
                STRESS_COLUMNS.iter().map(move |column| {
                    column
                        .replace('L', &length.to_string())
                        .replace('M', &(length + 1).to_string())
                })
            })
            .collect();
        if totals {
            columns.push("ta.cum(g)".into());
            columns.push("ta.vwap(g, anchor)".into());
        }
        // Lengths 1 and 2 have windows where a series does not move (`docs/pine-ta-parity.md`).
        let compared: Vec<usize> = (0..columns.len())
            .filter(|&index| !(columns[index].starts_with("ta.correlation") && lengths[0] == 1))
            .collect();
        let mut source = String::from(
            "//@version=6
indicator(\"Stress\")
s = float((bar_index * bar_index * 31 + bar_index * 17 + 5) % 11 - 4)
g = (bar_index * bar_index * 7 + bar_index) % 13 < 4 ? na : s
o = float((bar_index * 5) % 7)
anchor = bar_index % 17 == 9
",
        );
        for index in &compared {
            source.push_str(&format!("float v{index} = na\n"));
        }
        source.push_str(&format!("if {condition}\n"));
        for &index in &compared {
            source.push_str(&format!("    v{index} := {}\n", columns[index]));
        }
        for index in &compared {
            source.push_str(&format!("plot(v{index})\n"));
        }
        let names: Vec<(&str, &str)> = compared
            .iter()
            .map(|&index| (columns[index].as_str(), ""))
            .collect();
        let rows: Vec<(usize, Vec<f64>)> = logged_rows(text, tag)
            .into_iter()
            .map(|(bar, values)| (bar, compared.iter().map(|&index| values[index]).collect()))
            .collect();
        assert_matches_log(&source, &data, &names, &rows);
    }
}
