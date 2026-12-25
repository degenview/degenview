//! What the editor and the drawer show of a profile, worked out once when the profile arrives.
//!
//! The editor knows nothing of profiles. It is handed a [`ProfileMarks`] (a mark per measured line,
//! with the words of its tooltip already made) and draws it; painting never measures, sorts or
//! formats. Lines are one-based, as in the source.
//!
//! A mark's bar is the line's *time* (itself and everything it runs) on one scale for the whole
//! profile: the longest bar is the line that took the longest, and every label is that line's true
//! share of the script's time. Its heat is the line's *own* time (line time), so a loop's header is
//! long and cool when its body does the work, and the lines that do it are the warm ones.

use std::sync::Arc;

use super::model::{Completeness, Interruption, LineStats, ProfileReport, RegionKind};
use crate::i18n::{tr, tr_n};
use degenview_pine::compiler::normalize_source;

/// A line shows a mark only when it took at least this share of the script's time. Below it the
/// line stays quiet, though hovering it still names what it did.
pub const QUIET_SHARE: f64 = 0.001;
/// Lines that get a flame: the hottest by line time, if there are enough marked lines to rank.
const FLAMES: usize = 3;
const FLAME_MIN_LINES: usize = 4;
/// A line must have spent this share of the script itself to be called hot.
const FLAME_MIN_SHARE: f64 = 0.01;
const SNIPPET_CHARS: usize = 72;
const CALL_SITES_SHOWN: usize = 4;

/// One line's words, ready to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip {
    /// "Line 224", or "Code block: lines 221–255".
    pub title: String,
    /// A label and its value, in the order they are shown.
    pub rows: Vec<(&'static str, String)>,
    /// Sentences under the rows: what is not known, or what to do about it.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineMark {
    pub line: usize,
    /// The share of the script's time, as text: "22.3%".
    pub label: String,
    /// The bar's length as a fraction of the longest bar, 0 to 1. Never zero for a marked line.
    pub bar: f32,
    /// How much of the script's time the line spent itself relative to the line that spent the most,
    /// 0 to 1.
    pub heat: f32,
    pub flame: bool,
    /// The lines of the code block starting here.
    pub block: Option<(usize, usize)>,
    /// Whether the line is quiet: it took too small a share to draw, but can still be hovered.
    pub quiet: bool,
    pub tooltip: Tooltip,
}

/// A row of the ranked list.
#[derive(Clone, Debug, PartialEq)]
pub struct HotRow {
    pub line: usize,
    pub kind: RegionKind,
    /// The line's source, trimmed.
    pub snippet: String,
    pub time: String,
    pub line_time: String,
    pub executions: String,
    /// Share of the script's time spent in the line itself, 0 to 1, for the row's bar.
    pub line_share: f32,
}

/// Which card of the details a row belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SummaryGroup {
    /// Where the time goes.
    Hotspots,
    /// How it was measured.
    Measurement,
}

impl SummaryGroup {
    pub fn title(self) -> &'static str {
        match self {
            Self::Hotspots => tr!("Where the time goes"),
            Self::Measurement => tr!("How it was measured"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SummaryRow {
    pub group: SummaryGroup,
    pub label: &'static str,
    /// What goes under the label, saying what the value is of.
    pub note: Option<String>,
    pub value: String,
    /// The one-based line a click on the row goes to.
    pub line: Option<usize>,
}

/// The three figures at the top of a result.
#[derive(Clone, Debug, PartialEq)]
pub struct Totals {
    pub time: String,
    pub bars: String,
    pub executions: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileMarks {
    lines: Vec<LineMark>,
    pub hot: Vec<HotRow>,
    pub totals: Totals,
    /// The rest of the run's figures.
    pub summary: Vec<SummaryRow>,
    /// "Partial: cancelled after 120 of 500 bars", when the profile does not cover the run.
    pub caveat: Option<String>,
}

impl ProfileMarks {
    pub fn build(report: &ProfileReport, source: &str, compile_ns: u64) -> Self {
        let stats = report.lines();
        let total = report.summary.total_ns;
        let longest = stats.iter().map(|line| line.time_ns).max().unwrap_or(0);
        let hottest = stats
            .iter()
            .map(|line| line.line_time_ns)
            .max()
            .unwrap_or(0);
        let marked = stats
            .iter()
            .filter(|line| report.share(line.time_ns) >= QUIET_SHARE)
            .count();
        let flames: Vec<usize> = if marked >= FLAME_MIN_LINES {
            report
                .hottest_lines(FLAMES)
                .into_iter()
                .filter(|line| report.share(line.line_time_ns) >= FLAME_MIN_SHARE)
                .map(|line| line.line)
                .collect()
        } else {
            Vec::new()
        };
        let lines = stats
            .iter()
            .map(|line| {
                let share = report.share(line.time_ns);
                LineMark {
                    line: line.line,
                    label: percent(share),
                    bar: if longest == 0 {
                        0.0
                    } else {
                        (line.time_ns as f64 / longest as f64) as f32
                    },
                    heat: if hottest == 0 {
                        0.0
                    } else {
                        (line.line_time_ns as f64 / hottest as f64) as f32
                    },
                    flame: flames.contains(&line.line),
                    block: line.block,
                    quiet: share < QUIET_SHARE,
                    tooltip: tooltip(report, line, total),
                }
            })
            .collect();
        let text = normalize_source(source);
        let rows = report
            .hottest_lines(10)
            .into_iter()
            .map(|line| HotRow {
                line: line.line,
                kind: line.kind,
                snippet: snippet(&text, line.line),
                time: duration(line.time_ns),
                line_time: duration(line.line_time_ns),
                executions: count(line.executions),
                line_share: report.share(line.line_time_ns) as f32,
            })
            .collect();
        Self {
            lines,
            hot: rows,
            totals: totals(report),
            summary: summary(report, &text, compile_ns),
            caveat: caveat(report),
        }
    }

    /// The mark of a one-based line, if it ran.
    pub fn mark(&self, line: usize) -> Option<&LineMark> {
        self.lines
            .binary_search_by_key(&line, |mark| mark.line)
            .ok()
            .map(|index| &self.lines[index])
    }

    /// The marks in the one-based line range `first..=last`, for the lines on screen.
    pub fn in_view(&self, first: usize, last: usize) -> &[LineMark] {
        let start = self.lines.partition_point(|mark| mark.line < first);
        let end = self.lines.partition_point(|mark| mark.line <= last);
        &self.lines[start..end.max(start)]
    }

    /// The flamed lines, hottest first is not promised: they are in line order.
    #[cfg(test)]
    pub fn flames(&self) -> Vec<usize> {
        self.lines
            .iter()
            .filter(|mark| mark.flame)
            .map(|mark| mark.line)
            .collect()
    }
}

/// What the editor needs to draw the profile column.
#[derive(Clone, Debug)]
pub enum ProfileColumn {
    /// The profile is current: draw its marks.
    Marks(Arc<ProfileMarks>),
    /// The script's text is what was profiled but its inputs or data have changed since: its lines
    /// still match, so the marks stay, faded, until the profile is run again.
    Dated(Arc<ProfileMarks>),
    /// There is nothing to draw yet, or what there is describes other text. The column stays, so
    /// the text does not move, and says why when hovered.
    Empty(&'static str),
}

// MARK: Words

fn tooltip(report: &ProfileReport, line: &LineStats, total: u64) -> Tooltip {
    let table = &report.table;
    let stats = report.stats_of(line.region);
    let title = match line.block {
        Some((first, last)) if last > first => {
            tr!(
                "Code block: lines {first}–{last}",
                first = first,
                last = last
            )
        }
        _ => tr!("Line {line}", line = line.line),
    };
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let of_total = |ns: u64| {
        tr!(
            "{share} ({time} of {total})",
            share = percent(report.share(ns)),
            time = duration(ns),
            total = duration(total)
        )
    };
    rows.push((tr!("Time"), of_total(line.time_ns)));
    if line.line_time_ns != line.time_ns {
        rows.push((tr!("Line time"), of_total(line.line_time_ns)));
    }
    rows.push((tr!("Executions"), count(line.executions)));
    if line.kind == RegionKind::Loop
        && let Some(iterations) = report.iterations(line.region)
        && stats.executions > 0
    {
        rows.push((
            tr!("Iterations"),
            tr!(
                "{iterations} (about {average} per entry)",
                iterations = count(iterations),
                average = average_count(iterations, stats.executions)
            ),
        ));
    }
    if line.kind == RegionKind::Branch {
        let taken: Vec<String> = report
            .branch_executions(line.region)
            .into_iter()
            .map(|branch| branch.map_or_else(|| "–".to_owned(), count))
            .collect();
        if taken.len() > 1 {
            rows.push((tr!("Branches taken"), taken.join(" · ")));
        }
    }
    let mut notes = Vec::new();
    if line.executions > 0 {
        let average = stats_average(line);
        if average < report.summary.resolution_ns {
            notes.push(tr!(
                "Each run is shorter than the clock can tell apart ({resolution}), so its share is an estimate.",
                resolution = duration(report.summary.resolution_ns)
            ));
        } else {
            rows.push((
                tr!("Average"),
                tr!("{time} per execution", time = duration(average)),
            ));
        }
        rows.push((tr!("Slowest"), duration(line.slowest_ns)));
    }
    if line.kind == RegionKind::Function {
        let sites = report.call_sites_of(line.region);
        for site in sites.iter().take(CALL_SITES_SHOWN) {
            let at = table
                .enclosing(site.offset)
                .and_then(|index| table.get(index))
                .map_or(0, |region| region.start.line);
            rows.push((
                tr!("Called from"),
                tr!(
                    "line {line}: {calls} calls, {time}",
                    line = at,
                    calls = count(site.calls),
                    time = duration(site.inclusive_ns)
                ),
            ));
        }
        if sites.len() > CALL_SITES_SHOWN {
            notes.push(tr_n!(
                sites.len() - CALL_SITES_SHOWN,
                "and {count} more call site.",
                "and {count} more call sites."
            ));
        }
    }
    Tooltip { title, rows, notes }
}

/// Inclusive time per execution of the line's outermost region, in nanoseconds.
fn stats_average(line: &LineStats) -> u64 {
    line.time_ns.checked_div(line.executions).unwrap_or(0)
}

fn average_count(iterations: u64, entries: u64) -> String {
    let average = iterations as f64 / entries as f64;
    if average >= 10.0 {
        format!("{average:.0}")
    } else {
        format!("{average:.1}")
    }
}

fn summary(report: &ProfileReport, text: &str, compile_ns: u64) -> Vec<SummaryRow> {
    let s = report.summary;
    let row = |group: SummaryGroup,
               label: &'static str,
               note: Option<String>,
               value: String,
               line: Option<usize>| SummaryRow {
        group,
        label,
        note,
        value,
        line,
    };
    let (hot, measured) = (SummaryGroup::Hotspots, SummaryGroup::Measurement);
    let mut rows = Vec::new();
    if let Some(line) = report.hottest_lines(1).first() {
        rows.push(row(
            hot,
            tr!("Hottest line"),
            Some(tr!(
                "Line {line}: {snippet}",
                line = line.line,
                snippet = snippet(text, line.line)
            )),
            percent(report.share(line.line_time_ns)),
            Some(line.line),
        ));
    }
    if let Some((index, stats)) = report.hottest_block()
        && let Some(region) = report.table.get(index)
    {
        rows.push(row(
            hot,
            tr!("Hottest block"),
            Some(tr!(
                "Lines {first}–{last}",
                first = region.start.line,
                last = region.end.line.max(region.start.line)
            )),
            percent(report.share(stats.inclusive_ns)),
            Some(region.start.line),
        ));
    }
    if let Some((index, stats)) = report.hottest_function()
        && let Some(region) = report.table.get(index)
    {
        rows.push(row(
            hot,
            tr!("Hottest function"),
            Some(tr!(
                "{name}() · {calls} calls",
                name = region.name.as_deref().unwrap_or("?"),
                calls = count(stats.executions)
            )),
            percent(report.share(stats.inclusive_ns)),
            Some(region.start.line),
        ));
    }
    rows.push(row(
        measured,
        tr!("Not in any line"),
        Some(tr!(
            "{share} of the total: setting bars up, committing them and part of the profiler's own bookkeeping",
            share = percent(report.share(s.unattributed_ns()))
        )),
        duration(s.unattributed_ns()),
        None,
    ));
    if s.waited_ns > 0 {
        rows.push(row(
            measured,
            tr!("Waiting for data"),
            Some(tr!("Fetching data the script asked for; in no time here").to_owned()),
            duration(s.waited_ns),
            None,
        ));
    }
    rows.push(row(
        measured,
        tr!("Profiler overhead"),
        Some(tr!(
            "About {statement} per statement and {call} per function call, mostly inside the line measured; estimated, not subtracted",
            statement = duration(s.pair_cost_ns),
            call = duration(s.call_pair_cost_ns)
        )),
        format!("\u{2248} {}", duration(s.overhead_ns)),
        None,
    ));
    rows.push(row(
        measured,
        tr!("Clock resolution"),
        Some(tr!("Times shorter than this are estimates").to_owned()),
        duration(s.resolution_ns),
        None,
    ));
    rows.push(row(
        measured,
        tr!("Compiled in"),
        Some(tr!("Not part of the total").to_owned()),
        duration(compile_ns),
        None,
    ));
    rows
}

fn totals(report: &ProfileReport) -> Totals {
    let s = report.summary;
    Totals {
        time: duration(s.total_ns),
        bars: count(s.bars),
        executions: count(s.measured_executions),
    }
}

fn caveat(report: &ProfileReport) -> Option<String> {
    let Completeness::Partial(why) = &report.completeness else {
        return None;
    };
    if !report.per_bar {
        // One call over the series: there is no current bar to name.
        return Some(match why {
            Interruption::Cancelled => {
                tr!("Partial: cancelled before the script finished.").to_owned()
            }
            Interruption::TimedOut => {
                tr!("Partial: the script ran out of time before it finished.").to_owned()
            }
            Interruption::Failed(error) => {
                tr!("The script failed: {message}", message = error.message)
            }
        });
    }
    let bars = count(report.summary.bars);
    // The last counted bar may have been stopped part-way: it is in the figures, but not finished.
    let cut = report.summary.cut_bar;
    Some(match why {
        Interruption::Cancelled if cut => tr!("Partial: cancelled during bar {bars}.", bars = bars),
        Interruption::Cancelled => tr!("Partial: cancelled after {bars} bars.", bars = bars),
        Interruption::TimedOut if cut => tr!(
            "Partial: the script ran out of time during bar {bars}.",
            bars = bars
        ),
        Interruption::TimedOut => tr!(
            "Partial: the script ran out of time after {bars} bars.",
            bars = bars
        ),
        Interruption::Failed(error) => tr!(
            "Partial: the script failed on bar {bars}: {message}",
            bars = bars,
            message = error.message
        ),
    })
}

fn snippet(text: &str, line: usize) -> String {
    let source = text.split('\n').nth(line.saturating_sub(1)).unwrap_or("");
    let trimmed = source.trim();
    if trimmed.chars().count() <= SNIPPET_CHARS {
        return trimmed.to_owned();
    }
    let mut cut: String = trimmed.chars().take(SNIPPET_CHARS - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// "22.3%", "0.4%", "<0.1%", "100%". One decimal under 100%; "100%" only for a share that is all of
/// it, so a share just under (99.96%) reads "99.9%", not as certainty.
pub fn percent(share: f64) -> String {
    let percent = share * 100.0;
    if percent <= 0.0 {
        "0%".to_owned()
    } else if percent < 0.1 {
        "<0.1%".to_owned()
    } else if share >= 1.0 - 1e-9 {
        "100%".to_owned()
    } else {
        format!("{:.1}%", percent.min(99.9))
    }
}

/// A time with three significant figures at most: "850 ns", "12.3 \u{b5}s", "329 ms", "1.50 s". The
/// unit is chosen after rounding, so 999,999 ns is "1.00 ms", not "1000 \u{b5}s".
pub fn duration(ns: u64) -> String {
    if ns < 1_000 {
        return format!("{ns} ns");
    }
    const UNITS: [(&str, f64); 3] = [("\u{b5}s", 1e3), ("ms", 1e6), ("s", 1e9)];
    let mut unit = if ns < 1_000_000 {
        0
    } else if ns < 1_000_000_000 {
        1
    } else {
        2
    };
    loop {
        let (name, scale) = UNITS[unit];
        let value = ns as f64 / scale;
        let rounded = three_figures(value);
        if rounded >= 1000.0 && unit + 1 < UNITS.len() {
            unit += 1;
            continue;
        }
        let decimals = decimals_for(rounded);
        return format!("{rounded:.decimals$} {name}");
    }
}

/// How many decimals keep three significant figures of `value`.
fn decimals_for(value: f64) -> usize {
    if value >= 100.0 {
        0
    } else if value >= 10.0 {
        1
    } else {
        2
    }
}

/// `value` rounded to three significant figures. Rounding can carry into the next digit (99.96 is
/// 100.0), which has one figure fewer to show, so it is rounded again at that precision.
fn three_figures(value: f64) -> f64 {
    let round = |value: f64| {
        let factor = 10f64.powi(decimals_for(value) as i32);
        (value * factor).round() / factor
    };
    round(round(value))
}

/// "5,460".
pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_pine::profile::support::report;

    const STEP: u64 = 1_000;

    fn profiled(body: &str, bars: usize) -> (ProfileReport, ProfileMarks) {
        let report = super::super::model::from_pine_report(&report(body, bars, STEP));
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        let marks = ProfileMarks::build(&report, &source, 1_234_000);
        (report, marks)
    }

    #[test]
    fn durations_keep_three_figures_and_a_sensible_unit() {
        assert_eq!(duration(0), "0 ns");
        assert_eq!(duration(850), "850 ns");
        assert_eq!(duration(12_345), "12.3 \u{b5}s");
        assert_eq!(duration(329_000_000), "329 ms");
        assert_eq!(duration(1_500_000_000), "1.50 s");
    }

    #[test]
    fn a_duration_is_promoted_to_the_next_unit_when_rounding_reaches_a_thousand() {
        assert_eq!(duration(999), "999 ns");
        assert_eq!(duration(1_000), "1.00 \u{b5}s");
        assert_eq!(duration(999_499), "999 \u{b5}s");
        assert_eq!(duration(999_500), "1.00 ms");
        assert_eq!(duration(999_999), "1.00 ms");
        assert_eq!(
            duration(99_960),
            "100 \u{b5}s",
            "carried into the next digit"
        );
        assert_eq!(duration(9_996), "10.0 \u{b5}s");
        assert_eq!(duration(999_499_999), "999 ms");
        assert_eq!(duration(999_999_999), "1.00 s");
        assert_eq!(duration(1_000_000_000), "1.00 s");
        assert_eq!(duration(1_500_000_000), "1.50 s");
        assert_eq!(
            duration(2_000_000_000_000),
            "2000 s",
            "seconds have no next unit"
        );
    }

    #[test]
    fn percentages_name_the_very_small_and_do_not_round_up_to_certainty() {
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.00004), "<0.1%");
        assert_eq!(percent(0.001), "0.1%");
        assert_eq!(percent(0.223), "22.3%");
        assert_eq!(percent(0.567), "56.7%");
        assert_eq!(percent(0.99), "99.0%");
    }

    #[test]
    fn a_share_is_a_hundred_percent_only_when_it_is_all_of_it() {
        assert_eq!(percent(0.9994), "99.9%");
        assert_eq!(percent(0.99949), "99.9%");
        assert_eq!(percent(0.9995), "99.9%");
        assert_eq!(percent(0.9999), "99.9%");
        assert_eq!(percent(0.999_999), "99.9%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(1.0 + 1e-12), "100%");
        assert_eq!(percent(1.5), "100%");
    }

    #[test]
    fn counts_have_thousands_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(5460), "5,460");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn a_line_that_runs_has_a_mark_and_one_that_does_not_has_none() {
        let (_, marks) = profiled("x = close\nif close < 0\n    y = 1\nplot(x)\n", 20);
        assert!(marks.mark(3).is_some());
        assert!(marks.mark(4).is_some());
        assert!(marks.mark(5).is_none(), "the branch never ran");
        assert!(
            marks.mark(1).is_none(),
            "the script's header is not a region"
        );
        assert_eq!(marks.in_view(3, 4).len(), 2);
        assert!(marks.in_view(9, 12).is_empty());
    }

    #[test]
    fn the_longest_bar_is_the_longest_line_and_labels_are_true_shares() {
        let (report, marks) = profiled("t = 0.0\nfor i = 0 to 9\n    t += i\nplot(t)\n", 15);
        let header = marks.mark(4).unwrap();
        let body = marks.mark(5).unwrap();
        assert_eq!(header.bar, 1.0, "the loop includes its body");
        assert!(body.bar < 1.0 && body.bar > 0.0);
        let line = report.lines().into_iter().find(|l| l.line == 4).unwrap();
        assert_eq!(header.label, percent(report.share(line.time_ns)));
        assert_eq!(header.block, Some((4, 5)));
        assert!(body.block.is_none());
    }

    #[test]
    fn heat_follows_what_a_line_spends_itself_not_what_it_runs() {
        let (report, marks) = profiled("t = 0.0\nfor i = 0 to 9\n    t += i\nplot(t)\n", 15);
        let lines = report.lines();
        let hottest = lines.iter().map(|line| line.line_time_ns).max().unwrap();
        for line in &lines {
            let mark = marks.mark(line.line).unwrap();
            let expected = (line.line_time_ns as f64 / hottest as f64) as f32;
            assert_eq!(mark.heat, expected, "line {}", line.line);
        }
        // The loop's bar includes its body, so it is the longest bar whatever its own heat.
        assert_eq!(marks.mark(4).unwrap().bar, 1.0);
        assert!(marks.mark(4).unwrap().bar >= marks.mark(5).unwrap().bar);
    }

    #[test]
    fn flames_mark_the_three_hottest_lines_when_there_are_enough_to_rank() {
        let body = "a = close\nb = a + 1\nfor i = 0 to 20\n    c = b * i\n    d = c + i\n    e = d * 2\nplot(e)\n";
        let (report, marks) = profiled(body, 30);
        let mut expected: Vec<usize> = report
            .hottest_lines(3)
            .into_iter()
            .map(|line| line.line)
            .collect();
        expected.sort_unstable();
        assert_eq!(marks.flames(), expected);
        assert_eq!(expected.len(), 3);
        // Too few lines to rank: none.
        let (_, few) = profiled("a = close\nplot(a)\n", 30);
        assert!(few.flames().is_empty());
    }

    #[test]
    fn a_tooltip_for_a_loop_gives_time_line_time_executions_and_iterations() {
        let (_, marks) = profiled("t = 0.0\nfor i = 0 to 9\n    t += i\nplot(t)\n", 10);
        let tip = &marks.mark(4).unwrap().tooltip;
        assert_eq!(tip.title, "Code block: lines 4\u{2013}5");
        let labels: Vec<&str> = tip.rows.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels[..3], ["Time", "Line time", "Executions"]);
        assert!(labels.contains(&"Iterations"), "{labels:?}");
        let value = |wanted: &str| {
            tip.rows
                .iter()
                .find(|(label, _)| *label == wanted)
                .map(|(_, value)| value.clone())
                .unwrap()
        };
        assert_eq!(value("Executions"), "10");
        assert_eq!(value("Iterations"), "100 (about 10 per entry)");
        assert!(value("Time").contains("of"), "{}", value("Time"));
        let leaf = &marks.mark(5).unwrap().tooltip;
        assert_eq!(leaf.title, "Line 5");
        assert!(leaf.rows.iter().all(|(label, _)| *label != "Line time"));
    }

    #[test]
    fn a_tooltip_for_a_conditional_gives_each_branch() {
        let body = "x = 0.0\nif bar_index % 4 == 0\n    x := 1.0\nelse\n    x := 2.0\nplot(x)\n";
        let (_, marks) = profiled(body, 20);
        let tip = &marks.mark(4).unwrap().tooltip;
        let taken = tip
            .rows
            .iter()
            .find(|(label, _)| *label == "Branches taken")
            .map(|(_, value)| value.as_str());
        assert_eq!(taken, Some("5 \u{b7} 15"));
    }

    #[test]
    fn a_tooltip_for_a_function_lists_where_it_is_called_from() {
        let body = "f(x) =>\n    x * 2\na = f(close)\nb = f(open)\nplot(a + b)\n";
        let (_, marks) = profiled(body, 10);
        let tip = &marks.mark(3).unwrap().tooltip;
        let sites: Vec<&String> = tip
            .rows
            .iter()
            .filter(|(label, _)| *label == "Called from")
            .map(|(_, value)| value)
            .collect();
        assert_eq!(sites.len(), 2);
        assert!(sites[0].starts_with("line 5") || sites[0].starts_with("line 6"));
        assert!(sites[0].contains("10 calls"), "{}", sites[0]);
    }

    #[test]
    fn times_below_the_clocks_resolution_are_flagged_not_averaged() {
        let report = super::super::model::from_pine_report(&report("x = close\nplot(x)\n", 10, 1));
        let mut s = report.clone();
        s.summary.resolution_ns = 1_000_000;
        let marks = ProfileMarks::build(
            &s,
            "//@version=6\nindicator(\"T\")\nx = close\nplot(x)\n",
            0,
        );
        let tip = &marks.mark(3).unwrap().tooltip;
        assert!(tip.rows.iter().all(|(label, _)| *label != "Average"));
        assert!(
            tip.notes
                .iter()
                .any(|n| n.contains("shorter than the clock"))
        );
    }

    #[test]
    fn the_ranked_list_is_by_line_time_with_the_source_of_each_line() {
        let body = "a = close\nt = 0.0\nfor i = 0 to 9\n    t += i * 2\nplot(t + a)\n";
        let (report, marks) = profiled(body, 10);
        let expected: Vec<usize> = report
            .hottest_lines(10)
            .into_iter()
            .map(|line| line.line)
            .collect();
        let listed: Vec<usize> = marks.hot.iter().map(|row| row.line).collect();
        assert_eq!(listed, expected);
        let row = marks.hot.iter().find(|row| row.line == 6).unwrap();
        assert_eq!(row.snippet, "t += i * 2");
        assert!(
            marks
                .hot
                .windows(2)
                .all(|pair| pair[0].line_share >= pair[1].line_share)
        );
        assert!(marks.hot.len() <= 10);
    }

    #[test]
    fn a_long_line_is_cut_with_an_ellipsis_and_unicode_is_not_split() {
        let long = format!("x = {}", "\u{3c0} + ".repeat(60));
        let text = format!("//@version=6\nindicator(\"T\")\n{long}1\n");
        let cut = snippet(&text, 3);
        assert_eq!(cut.chars().count(), SNIPPET_CHARS);
        assert!(cut.ends_with('\u{2026}'));
        assert_eq!(snippet(&text, 99), "");
    }

    #[test]
    fn the_summary_names_the_run_and_what_is_not_in_any_line() {
        let (report, marks) = profiled("x = close\nplot(x)\n", 25);
        let labels: Vec<&str> = marks.summary.iter().map(|row| row.label).collect();
        for wanted in [
            "Hottest line",
            "Not in any line",
            "Profiler overhead",
            "Clock resolution",
            "Compiled in",
        ] {
            assert!(labels.contains(&wanted), "{wanted} in {labels:?}");
        }
        assert_eq!(marks.totals.time, duration(report.summary.total_ns));
        assert_eq!(marks.totals.bars, "25");
        assert_eq!(
            marks.totals.executions,
            count(report.summary.measured_executions)
        );
        let hottest = marks.summary.iter().find(|row| row.label == "Hottest line");
        assert!(hottest.is_some_and(|row| row.line.is_some()));
        assert!(
            marks
                .summary
                .iter()
                .filter(|row| row.group == SummaryGroup::Hotspots)
                .all(|row| row.line.is_some()),
            "every hotspot goes to its line"
        );
        assert!(
            marks
                .summary
                .iter()
                .filter(|row| row.group == SummaryGroup::Measurement)
                .all(|row| row.line.is_none())
        );
        assert!(marks.caveat.is_none());
    }

    #[test]
    fn a_partial_profile_says_how_far_it_got_and_why() {
        let (mut report, _) = profiled("x = close\nplot(x)\n", 25);
        report.completeness = Completeness::Partial(Interruption::Cancelled);
        let caveat = ProfileMarks::build(&report, "", 0).caveat.unwrap();
        assert_eq!(caveat, "Partial: cancelled after 25 bars.");
        report.summary.cut_bar = true;
        assert_eq!(
            ProfileMarks::build(&report, "", 0).caveat.unwrap(),
            "Partial: cancelled during bar 25."
        );
        report.summary.cut_bar = false;
        report.completeness = Completeness::Partial(Interruption::TimedOut);
        assert!(
            ProfileMarks::build(&report, "", 0)
                .caveat
                .unwrap()
                .contains("ran out of time")
        );
    }

    #[test]
    fn a_partial_single_pass_profile_does_not_name_a_bar() {
        let (mut report, _) = profiled("x = close\nplot(x)\n", 25);
        report.per_bar = false;
        report.summary.cut_bar = true;
        report.completeness = Completeness::Partial(Interruption::Cancelled);
        assert_eq!(
            ProfileMarks::build(&report, "", 0).caveat.unwrap(),
            "Partial: cancelled before the script finished."
        );
        report.completeness = Completeness::Partial(Interruption::TimedOut);
        assert_eq!(
            ProfileMarks::build(&report, "", 0).caveat.unwrap(),
            "Partial: the script ran out of time before it finished."
        );
    }

    #[test]
    fn lines_too_small_to_draw_are_quiet_but_still_have_a_tooltip() {
        let (report, _) = profiled("x = close\nplot(x)\n", 25);
        let mut tiny = report.clone();
        tiny.summary.total_ns *= 10_000;
        let marks = ProfileMarks::build(&tiny, "", 0);
        let mark = marks.mark(3).unwrap();
        assert!(mark.quiet);
        assert!(!mark.tooltip.rows.is_empty());
        assert!(mark.bar > 0.0);
    }
}
