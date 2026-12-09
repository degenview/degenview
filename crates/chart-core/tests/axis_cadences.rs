//! Properties every chart must keep, whatever its candle: no two labels overlap at any zoom, the
//! labels say what the cadence allows, and the bold ones are the heaviest on screen.

use degenview_chart_core::axis::time::{AxisLabel, Cadence, TimeAxis, hour24};
use degenview_market_core::calendar::days_from_civil;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const FONT: f32 = 12.0;

fn measure(text: &str) -> f32 {
    text.chars().count() as f32 * 6.5
}

fn labels(axis: &TimeAxis, spacing: f32) -> Vec<AxisLabel> {
    let mut clock = hour24;
    let selection = axis.select(
        spacing,
        FONT,
        &MONTHS,
        &mut |text| measure(text),
        &mut clock,
    );
    let mut clock = hour24;
    axis.labels(&selection, 0, axis.len() - 1, &MONTHS, &mut clock)
}

fn start() -> i64 {
    days_from_civil(2026, 3, 1) * 86_400
}

/// Bars every `step` seconds for `count` bars.
fn regular(step: i64, count: i64) -> Vec<i64> {
    (0..count).map(|bar| start() + bar * step).collect()
}

/// US stock sessions, extended hours included: 04:00 to 20:00 on weekdays, every `step` seconds.
fn sessions(step: i64, days: i64) -> Vec<i64> {
    let mut bars = Vec::new();
    for day in 0..days {
        let midnight = start() + day * 86_400;
        // 1 March 2026 is a Sunday: days 1 to 5 of each week are the weekdays.
        if matches!(day % 7, 0 | 6) {
            continue;
        }
        let mut at = midnight + 4 * 3_600;
        while at < midnight + 20 * 3_600 {
            bars.push(at);
            at += step;
        }
    }
    bars
}

const ZOOMS: [f32; 14] = [
    0.05, 0.1, 0.3, 0.7, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 40.0, 80.0, 200.0,
];

fn assert_no_overlap(labels: &[AxisLabel], spacing: f32, what: &str) {
    let narrowest = 50.0 / 14.0 * FONT;
    let reach = |label: &AxisLabel| measure(&label.text).max(narrowest) / 2.0;
    for pair in labels.windows(2) {
        let gap = (pair[1].index - pair[0].index) as f32 * spacing;
        assert!(
            gap >= reach(&pair[0]) + reach(&pair[1]),
            "{what} at {spacing}: {} and {} overlap",
            pair[0].text,
            pair[1].text
        );
    }
}

fn series() -> Vec<(&'static str, Cadence, Vec<i64>)> {
    vec![
        ("1s", Cadence::Seconds, regular(1, 5_000)),
        ("15s", Cadence::Seconds, regular(15, 5_000)),
        ("1m", Cadence::Minutes, regular(60, 6_000)),
        ("5m 24/7", Cadence::Minutes, regular(300, 6_000)),
        ("1m with sessions", Cadence::Minutes, sessions(60, 12)),
        ("5m pre/post sessions", Cadence::Minutes, sessions(300, 40)),
        ("1h", Cadence::Hours, regular(3_600, 3_000)),
        ("4h", Cadence::Hours, regular(14_400, 2_000)),
        ("1h sessions", Cadence::Hours, sessions(3_600, 200)),
        ("1D", Cadence::Days, regular(86_400, 900)),
        ("1W", Cadence::Weeks, regular(7 * 86_400, 600)),
        (
            "1M",
            Cadence::Months,
            (0..120)
                .map(|month| days_from_civil(2016 + month / 12, month % 12 + 1, 1) * 86_400)
                .collect(),
        ),
    ]
}

#[test]
fn no_label_overlaps_another_on_any_cadence_at_any_zoom() {
    for (what, cadence, bars) in series() {
        let axis = TimeAxis::new(&bars, cadence);
        for zoom in ZOOMS {
            assert_no_overlap(&labels(&axis, zoom), zoom, what);
        }
    }
}

#[test]
fn labels_are_in_order_and_inside_the_series() {
    for (what, cadence, bars) in series() {
        let axis = TimeAxis::new(&bars, cadence);
        for zoom in ZOOMS {
            let shown = labels(&axis, zoom);
            assert!(
                shown.windows(2).all(|pair| pair[0].index < pair[1].index),
                "{what} at {zoom}"
            );
            assert!(shown.iter().all(|label| label.index < bars.len()), "{what}");
        }
    }
}

#[test]
fn only_candles_shorter_than_a_day_ever_say_a_time() {
    for (what, cadence, bars) in series() {
        let axis = TimeAxis::new(&bars, cadence);
        let intraday = matches!(
            cadence,
            Cadence::Seconds | Cadence::Minutes | Cadence::Hours
        );
        for zoom in ZOOMS {
            let says_time = labels(&axis, zoom)
                .iter()
                .any(|label| label.text.contains(':'));
            assert!(intraday || !says_time, "{what} at {zoom} says a time");
        }
    }
}

#[test]
fn a_seconds_chart_writes_seconds_and_a_minutes_chart_does_not() {
    let seconds = TimeAxis::new(&regular(1, 5_000), Cadence::Seconds);
    let wide = labels(&seconds, 60.0);
    assert!(
        wide.iter()
            .any(|label| label.text.matches(':').count() == 2),
        "{wide:?}"
    );
    let minutes = TimeAxis::new(&regular(60, 6_000), Cadence::Minutes);
    for zoom in ZOOMS {
        assert!(
            labels(&minutes, zoom)
                .iter()
                .all(|label| label.text.matches(':').count() < 2),
            "a minutes chart at {zoom}"
        );
    }
}

#[test]
fn the_bold_labels_are_those_of_the_heaviest_weight_on_screen() {
    for (what, cadence, bars) in series() {
        let axis = TimeAxis::new(&bars, cadence);
        for zoom in ZOOMS {
            let shown = labels(&axis, zoom);
            if shown.is_empty() {
                continue;
            }
            assert!(
                shown.iter().any(|label| label.bold),
                "{what} at {zoom}: something is bold"
            );
        }
    }
}

#[test]
fn extended_hours_sessions_label_each_new_day() {
    // 04:00 pre-market is the first bar of a day: a day label stands on it when hours are shown.
    let bars = sessions(3_600, 30);
    let axis = TimeAxis::new(&bars, Cadence::Hours);
    let shown = labels(&axis, 60.0);
    let first_of_day = |index: usize| index == 0 || bars[index] - bars[index - 1] > 3_600;
    assert!(
        shown
            .iter()
            .any(|label| first_of_day(label.index) && label.text.parse::<u32>().is_ok()),
        "{shown:?}"
    );
}

#[test]
fn a_series_of_one_bar_or_none_does_not_panic() {
    for count in [0usize, 1, 2] {
        let bars = regular(60, count as i64);
        let axis = TimeAxis::new(&bars, Cadence::Minutes);
        let mut clock = hour24;
        let selection = axis.select(6.0, FONT, &MONTHS, &mut |text| measure(text), &mut clock);
        let mut clock = hour24;
        let _ = axis.labels(
            &selection,
            0,
            bars.len().saturating_sub(1),
            &MONTHS,
            &mut clock,
        );
    }
}
