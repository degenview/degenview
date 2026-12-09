use super::*;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Seconds since 1970 of a UTC moment.
fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    degenview_market_core::calendar::days_from_civil(year, month, day) * 86_400
        + hour * 3_600
        + minute * 60
}

/// Six pixels to the character, which is what the fixed-width test font measures.
fn measure(text: &str) -> f32 {
    text.chars().count() as f32 * 6.0
}

fn labels(axis: &TimeAxis, spacing: f32) -> Vec<AxisLabel> {
    let mut clock = hour24;
    let selection = axis.select(
        spacing,
        12.0,
        &MONTHS,
        &mut |text| measure(text),
        &mut clock,
    );
    let mut clock = hour24;
    axis.labels(&selection, 0, axis.len() - 1, &MONTHS, &mut clock)
}

fn texts(labels: &[AxisLabel]) -> String {
    labels
        .iter()
        .map(|label| format!("{}{}", label.text, if label.bold { "*" } else { "" }))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_bar_is_weighed_by_the_biggest_unit_that_changed() {
    assert_eq!(
        weight_between(at(2026, 12, 31, 23, 0), at(2027, 1, 1, 0, 0)),
        YEAR
    );
    assert_eq!(
        weight_between(at(2026, 11, 30, 12, 0), at(2026, 12, 1, 0, 0)),
        MONTH
    );
    // Monday 7 December follows Friday 4 December.
    assert_eq!(
        weight_between(at(2026, 12, 4, 20, 0), at(2026, 12, 7, 14, 30)),
        WEEK
    );
    assert_eq!(
        weight_between(at(2026, 12, 1, 20, 0), at(2026, 12, 2, 14, 30)),
        DAY
    );
}

#[test]
fn an_hour_is_weighed_by_the_roundest_boundary_it_crossed() {
    // 14:30 to 15:30 crosses 15:00, a multiple of 3.
    assert_eq!(
        weight_between(at(2026, 12, 2, 14, 30), at(2026, 12, 2, 15, 30)),
        HOUR + 1
    );
    // 17:30 to 18:30 crosses 18:00, a multiple of 6.
    assert_eq!(
        weight_between(at(2026, 12, 2, 17, 30), at(2026, 12, 2, 18, 30)),
        HOUR + 2
    );
    // A 4 hour bar from 13:30 to 17:30 crosses 15:00 as well.
    assert_eq!(
        weight_between(at(2026, 12, 2, 13, 30), at(2026, 12, 2, 17, 30)),
        HOUR + 1
    );
    assert_eq!(
        weight_between(at(2026, 12, 2, 15, 30), at(2026, 12, 2, 16, 30)),
        HOUR
    );
}

#[test]
fn a_minute_is_weighed_by_the_roundest_boundary_it_crossed() {
    assert_eq!(
        weight_between(at(2026, 12, 2, 14, 29), at(2026, 12, 2, 14, 30)),
        MINUTE + 2
    );
    assert_eq!(
        weight_between(at(2026, 12, 2, 14, 4), at(2026, 12, 2, 14, 5)),
        MINUTE + 1
    );
    assert_eq!(
        weight_between(at(2026, 12, 2, 14, 6), at(2026, 12, 2, 14, 7)),
        MINUTE
    );
}

#[test]
fn a_week_is_a_monday_to_a_sunday_across_a_month_end() {
    // 1 December 2026 is a Tuesday: the week of Monday 30 November is one week, in two months.
    assert_eq!(
        weight_between(at(2026, 11, 30, 12, 0), at(2026, 12, 1, 0, 0)),
        MONTH
    );
    assert_eq!(
        weight_between(at(2026, 12, 1, 12, 0), at(2026, 12, 2, 0, 0)),
        DAY
    );
    assert_eq!(
        weight_between(at(2026, 12, 6, 12, 0), at(2026, 12, 7, 0, 0)),
        WEEK
    );
}

#[test]
fn weeks_and_days_compete_as_days_and_the_odd_months_win_over_the_others() {
    let local = |month: i64| Local {
        year: 2026,
        month,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
    };
    assert_eq!(rank_of(WEEK, &local(5)), DAY);
    assert_eq!(rank_of(MONTH, &local(7)), YEAR - 1);
    assert_eq!(rank_of(MONTH, &local(3)), YEAR - 2);
    assert_eq!(rank_of(MONTH, &local(12)), MONTH);
}

#[test]
fn a_clock_replaces_the_24_hour_label() {
    let times: Vec<i64> = (0..30)
        .map(|hour| at(2026, 12, 31, 12, 0) + hour * 3_600)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Hours);
    let mut clock = |hour: u32, minute: u32, second: Option<u32>| {
        assert!(second.is_none());
        format!("{hour}h{minute:02}")
    };
    let selection = axis.select(80.0, 12.0, &MONTHS, &mut |text| measure(text), &mut clock);
    let mut clock = |hour: u32, minute: u32, _: Option<u32>| format!("{hour}h{minute:02}");
    let shown = axis.labels(&selection, 0, axis.len() - 1, &MONTHS, &mut clock);
    assert!(shown.iter().any(|label| label.text == "15h00"), "{shown:?}");
}

#[test]
fn an_intraday_chart_labels_its_hours_days_months_and_years() {
    let times: Vec<i64> = (0..30)
        .map(|hour| at(2026, 12, 31, 12, 0) + hour * 3_600)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Hours);
    let all = labels(&axis, 80.0);
    let text = texts(&all);
    // The year is the heaviest label, so it alone is bold; 12:00 of the 31st is the first bar.
    assert!(text.contains("2027*"), "{text}");
    assert!(text.contains("15:00"), "{text}");
    assert!(!text.contains("Jan"), "{text}");
}

#[test]
fn a_daily_chart_never_shows_a_time() {
    let times: Vec<i64> = (0..120)
        .map(|day| at(2026, 10, 1, 0, 0) + day * 86_400)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Days);
    for zoom in [0.3, 1.0, 3.0, 8.0, 20.0] {
        let shown = labels(&axis, zoom);
        assert!(shown.iter().all(|label| !label.text.contains(':')));
    }
}

#[test]
fn zoomed_far_out_only_months_are_left_and_they_never_overlap() {
    let times: Vec<i64> = (0..24 * 200)
        .map(|hour| at(2026, 6, 1, 0, 0) + hour * 3_600)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Hours);
    let text = texts(&labels(&axis, 0.05));
    for day in ["1", "15", "16:00"] {
        assert!(!text.split(' ').any(|label| label == day), "{text}");
    }
    assert!(text.contains("Jul*"), "{text}");
}

#[test]
fn no_two_labels_overlap_at_any_zoom() {
    let times: Vec<i64> = (0..24 * 120)
        .map(|hour| at(2026, 9, 1, 0, 0) + hour * 3_600)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Hours);
    for spacing in [0.05, 0.2, 0.5, 1.0, 2.0, 3.0, 6.0, 10.0, 25.0, 60.0] {
        let shown = labels(&axis, spacing);
        for pair in shown.windows(2) {
            let reach = |label: &AxisLabel| measure(&label.text).max(50.0 / 14.0 * 12.0) / 2.0;
            let gap = (pair[1].index - pair[0].index) as f32 * spacing;
            assert!(
                gap >= reach(&pair[0]) + reach(&pair[1]),
                "{} and {} overlap at {spacing}",
                pair[0].text,
                pair[1].text
            );
        }
    }
}

#[test]
fn the_heaviest_label_on_screen_is_the_bold_one() {
    // Half-hour bars from 12:30: the hours are weighed one level over the half hours.
    let times: Vec<i64> = (0..48)
        .map(|half| at(2026, 12, 2, 12, 30) + half * 1_800)
        .collect();
    let axis = TimeAxis::new(&times, Cadence::Minutes);
    let mut clock = hour24;
    let selection = axis.select(40.0, 12.0, &MONTHS, &mut |text| measure(text), &mut clock);
    let mut clock = hour24;
    let shown = axis.labels(&selection, 1, 47, &MONTHS, &mut clock);
    // The new day (3 December at 00:00) is the heaviest mark and the only bold one.
    let bold: Vec<&str> = shown
        .iter()
        .filter(|label| label.bold)
        .map(|label| label.text.as_str())
        .collect();
    assert_eq!(bold, ["3"]);
    assert!(shown.iter().filter(|label| !label.bold).count() > 3);
}

#[test]
fn an_empty_chart_has_no_labels() {
    let axis = TimeAxis::new(&[], Cadence::Hours);
    assert!(axis.is_empty());
    let mut clock = hour24;
    let selection = axis.select(6.0, 12.0, &MONTHS, &mut |text| measure(text), &mut clock);
    let mut clock = hour24;
    assert!(
        axis.labels(&selection, 0, 0, &MONTHS, &mut clock)
            .is_empty()
    );
}
