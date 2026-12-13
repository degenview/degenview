use super::*;
use crate::pine::compiler::output_sites::{OutputKind, OutputSite};
use crate::pine::outputs::{DISPLAY_ALL, DISPLAY_SCREENER};
use std::collections::BTreeMap;

fn ready(label: &str, plots: &[(usize, Option<f64>, Option<f64>)]) -> Row {
    let mut row = Row::waiting(label, label);
    row.state = RowState::Ready;
    for &(site, last, previous) in plots {
        row.cells.insert(
            site,
            Cell {
                last,
                previous,
                colour: None,
            },
        );
    }
    row
}

fn with_bars(mut row: Row, previous: f64, last: f64) -> Row {
    let bar = |close: f64| Bar {
        open: close - 1.0,
        high: close + 2.0,
        low: close - 3.0,
        close,
    };
    row.previous_bar = Some(bar(previous));
    row.last_bar = Some(bar(last));
    row
}

fn plot_filter(
    condition: Condition,
    target: Target,
    first: Option<f64>,
    second: Option<f64>,
) -> Filter {
    Filter {
        kind: FilterKind::Plot {
            site: 1,
            condition,
            target,
            values: [first, second],
        },
    }
}

#[test]
fn comparisons_against_a_typed_value() {
    let row = ready("A", &[(1, Some(10.0), Some(9.0))]);
    let keeps =
        |condition, value| plot_filter(condition, Target::Value, Some(value), None).keeps(&row);
    assert!(keeps(Condition::Above, 9.0));
    assert!(!keeps(Condition::Above, 10.0));
    assert!(keeps(Condition::AboveOrEqual, 10.0));
    assert!(keeps(Condition::Below, 11.0));
    assert!(!keeps(Condition::Below, 10.0));
    assert!(keeps(Condition::BelowOrEqual, 10.0));
    assert!(keeps(Condition::Equal, 10.0 + 1e-12));
    assert!(!keeps(Condition::Equal, 10.1));
}

#[test]
fn ranges_ignore_which_number_came_first() {
    let row = ready("A", &[(1, Some(10.0), None)]);
    let range = |condition, a, b| plot_filter(condition, Target::Value, Some(a), Some(b));
    assert!(range(Condition::Between, 12.0, 8.0).keeps(&row));
    assert!(
        range(Condition::Between, 10.0, 12.0).keeps(&row),
        "ends are in"
    );
    assert!(!range(Condition::Outside, 8.0, 12.0).keeps(&row));
    assert!(range(Condition::Outside, 11.0, 12.0).keeps(&row));
}

#[test]
fn a_cross_reads_the_previous_bar_of_both_sides() {
    // The plot goes from 9 to 11 while the close goes from 10 to 10: it crosses up.
    let row = with_bars(ready("A", &[(1, Some(11.0), Some(9.0))]), 10.0, 10.0);
    let cross = |condition| plot_filter(condition, Target::Price, None, None).keeps(&row);
    assert!(cross(Condition::Crosses));
    assert!(cross(Condition::CrossesUp));
    assert!(!cross(Condition::CrossesDown));
    // A plot that stays above does not cross.
    let above = with_bars(ready("B", &[(1, Some(12.0), Some(11.0))]), 10.0, 10.0);
    assert!(!plot_filter(Condition::Crosses, Target::Price, None, None).keeps(&above));
    // Nothing to compare with on the previous bar.
    let none = with_bars(ready("C", &[(1, Some(12.0), None)]), 10.0, 10.0);
    assert!(!plot_filter(Condition::Crosses, Target::Price, None, None).keeps(&none));
}

#[test]
fn a_plot_is_compared_with_the_bars_prices_and_with_another_plot() {
    let row = with_bars(
        ready("A", &[(1, Some(8.0), Some(8.0)), (2, Some(5.0), Some(5.0))]),
        10.0,
        10.0,
    );
    // Close 10, open 9, high 12, low 7.
    let against = |target| plot_filter(Condition::Above, target, None, None).keeps(&row);
    assert!(!against(Target::Price));
    assert!(plot_filter(Condition::Above, Target::Low, None, None).keeps(&row));
    assert!(!plot_filter(Condition::Above, Target::Open, None, None).keeps(&row));
    assert!(plot_filter(Condition::Above, Target::Plot(2), None, None).keeps(&row));
}

#[test]
fn percent_conditions_are_of_the_target() {
    let row = with_bars(ready("A", &[(1, Some(110.0), None)]), 100.0, 100.0);
    let by =
        |condition, percent| plot_filter(condition, Target::Price, Some(percent), None).keeps(&row);
    assert!(by(Condition::AboveByPercent, 5.0));
    assert!(!by(Condition::AboveByPercent, 10.5));
    assert!(!by(Condition::BelowByPercent, 5.0));
}

#[test]
fn a_filter_waits_for_what_it_needs() {
    assert!(!plot_filter(Condition::Above, Target::Value, None, None).is_active());
    assert!(plot_filter(Condition::Above, Target::Value, Some(1.0), None).is_active());
    assert!(plot_filter(Condition::Above, Target::Price, None, None).is_active());
    assert!(!plot_filter(Condition::Between, Target::Value, Some(1.0), None).is_active());
    assert!(plot_filter(Condition::Between, Target::Value, Some(1.0), Some(2.0)).is_active());
    assert!(!plot_filter(Condition::Between, Target::Price, Some(1.0), Some(2.0)).is_active());
    assert!(!plot_filter(Condition::AboveByPercent, Target::Value, Some(1.0), None).is_active());
    assert!(!plot_filter(Condition::AboveByPercent, Target::Price, None, None).is_active());
    // An inactive filter keeps everything, even a market that failed.
    let failed = Row::failed("A", "A", RowError::NoCandles);
    assert!(plot_filter(Condition::Above, Target::Value, None, None).keeps(&failed));
    assert!(!plot_filter(Condition::Above, Target::Value, Some(1.0), None).keeps(&failed));
}

#[test]
fn a_missing_value_never_satisfies_an_active_filter() {
    let row = ready("A", &[(1, None, None)]);
    assert!(!plot_filter(Condition::Below, Target::Value, Some(1.0), None).keeps(&row));
    let unknown_plot = ready("B", &[]);
    assert!(!plot_filter(Condition::Below, Target::Value, Some(1.0), None).keeps(&unknown_plot));
}

#[test]
fn an_alert_filter_asks_for_the_last_bar() {
    let mut row = ready("A", &[]);
    row.alerts.insert(7, true);
    row.alerts.insert(8, false);
    assert!(Filter::alert(7).keeps(&row));
    assert!(!Filter::alert(8).keeps(&row));
    assert!(!Filter::alert(9).keeps(&row));
    let off = Filter {
        kind: FilterKind::Alert { site: 8, on: false },
    };
    assert!(off.keeps(&row), "an alert that is not asked for keeps all");
}

#[test]
fn rows_are_filtered_and_sorted_with_the_blanks_last() {
    let rows = vec![
        ready("B10", &[(1, Some(2.0), None)]),
        ready("B2", &[(1, None, None)]),
        ready("A", &[(1, Some(5.0), None)]),
        ready("C", &[(1, Some(1.0), None)]),
    ];
    let labels = |shown: Vec<usize>| -> Vec<&str> {
        shown
            .into_iter()
            .map(|index| rows[index].label.as_str())
            .collect()
    };
    let sort = |key, descending| Some(Sort { key, descending });
    assert_eq!(labels(visible(&rows, &[], None)), ["B10", "B2", "A", "C"]);
    assert_eq!(
        labels(visible(&rows, &[], sort(SortKey::Symbol, false))),
        ["A", "B2", "B10", "C"],
        "numbers inside names sort as numbers"
    );
    assert_eq!(
        labels(visible(&rows, &[], sort(SortKey::Plot(1), true))),
        ["A", "B10", "C", "B2"]
    );
    assert_eq!(
        labels(visible(&rows, &[], sort(SortKey::Plot(1), false))),
        ["C", "B10", "A", "B2"]
    );
    let above_one = plot_filter(Condition::Above, Target::Value, Some(1.5), None);
    assert_eq!(
        labels(visible(&rows, &[above_one], sort(SortKey::Plot(1), false))),
        ["B10", "A"]
    );
}

fn site(site: usize, kind: OutputKind, title: Option<&str>, display: Option<u32>) -> OutputSite {
    OutputSite {
        site,
        kind,
        title: title.map(str::to_owned),
        display,
        offset: site,
    }
}

#[test]
fn the_first_ten_allowed_plots_are_columns() {
    let mut sites = vec![site(0, OutputKind::Plot, Some("hidden"), Some(0))];
    sites.extend((1..=12).map(|n| site(n, OutputKind::Plot, None, None)));
    sites.push(site(20, OutputKind::Condition, Some("Cross"), None));
    let columns = Columns::of(&sites);
    assert_eq!(columns.plots.len(), 13);
    assert_eq!(columns.alerts.len(), 1);
    let shown: Vec<usize> = columns
        .shown(&BTreeMap::new())
        .iter()
        .map(|c| c.site)
        .collect();
    assert_eq!(shown, (1..=10).collect::<Vec<_>>());
    // The user's choices win both ways.
    let chosen = BTreeMap::from([(0, true), (1, false), (11, true)]);
    let shown: Vec<usize> = columns.shown(&chosen).iter().map(|c| c.site).collect();
    assert_eq!(shown, [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    assert_eq!(
        columns.plots.iter().find(|c| c.site == 3).unwrap().ordinal,
        4,
        "the hidden plot counts"
    );
}

#[test]
fn a_plot_leaves_the_screener_by_clearing_its_bit() {
    let sites = [
        site(
            1,
            OutputKind::Plot,
            None,
            Some(DISPLAY_ALL & !DISPLAY_SCREENER),
        ),
        site(2, OutputKind::Plot, None, Some(DISPLAY_SCREENER)),
    ];
    let columns = Columns::of(&sites);
    assert!(!columns.plots[0].allowed);
    assert!(columns.plots[1].allowed);
}

#[test]
fn only_the_scan_choices_ask_for_a_rescan() {
    let spec = ScreenSpec::default();
    let mut other = spec.clone();
    other.filters.push(Filter::alert(1));
    other.sort = Some(Sort {
        key: SortKey::Symbol,
        descending: false,
    });
    other.columns.insert(1, false);
    assert!(spec.same_scan(&other));
    other.timeframe = degenview_market_core::Timeframe::HOUR_4;
    assert!(!spec.same_scan(&other));
}

#[test]
fn choosing_another_script_clears_what_belonged_to_the_old_one() {
    let mut spec = ScreenSpec {
        script: Some("one".to_owned()),
        ..ScreenSpec::default()
    };
    spec.filters.push(Filter::alert(1));
    spec.columns.insert(2, false);
    spec.choose_script(Some("one".to_owned()));
    assert_eq!(spec.filters.len(), 1, "the same script keeps its screen");
    spec.choose_script(Some("two".to_owned()));
    assert!(spec.filters.is_empty() && spec.columns.is_empty());
}

#[test]
fn a_saved_screen_reads_back_and_an_empty_one_reads_as_the_default() {
    let mut spec = ScreenSpec {
        watchlist: Some(7),
        script: Some("builtin:ma_cross".to_owned()),
        timeframe: degenview_market_core::Timeframe::HOUR_4,
        ..ScreenSpec::default()
    };
    spec.filters.push(plot_filter(
        Condition::Between,
        Target::Value,
        Some(1.0),
        Some(2.0),
    ));
    spec.filters.push(Filter::alert(5));
    spec.sort = Some(Sort {
        key: SortKey::Plot(3),
        descending: true,
    });
    spec.columns.insert(4, false);
    let json = serde_json::to_string(&spec).unwrap();
    assert_eq!(serde_json::from_str::<ScreenSpec>(&json).unwrap(), spec);
    assert_eq!(
        serde_json::from_str::<ScreenSpec>("{}").unwrap(),
        ScreenSpec::default()
    );
}

#[test]
fn a_csv_quotes_what_needs_it() {
    let text = export(
        &["Symbol".to_owned(), "A, B".to_owned()],
        &[vec!["BTC".to_owned(), "1.5".to_owned()]],
    );
    assert_eq!(text, "Symbol,\"A, B\"\nBTC,1.5\n");
}
