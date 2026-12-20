use super::*;
use std::collections::HashSet;

fn ids(columns: &[ChartColumn]) -> Vec<Vec<u64>> {
    columns
        .iter()
        .map(|column| column.chart_ids().to_vec())
        .collect()
}

fn grid(columns: &[&[u64]]) -> Vec<ChartColumn> {
    columns
        .iter()
        .enumerate()
        .map(|(index, charts)| ChartColumn::new(100 + index as u64, charts.to_vec()))
        .collect()
}

#[test]
fn no_persisted_columns_gives_two_column_row_major_grid() {
    let columns = resolved(None, &[1, 2, 3, 4, 5], &mut 10);
    assert_eq!(ids(&columns), vec![vec![1, 3, 5], vec![2, 4]]);
}

#[test]
fn resolution_removes_stale_duplicate_and_empty_membership() {
    let charts = [1, 2, 3, 4];
    let saved = grid(&[&[1, 2, 99], &[2], &[3]]);
    let columns = resolved(Some(&saved), &charts, &mut 10);
    let flat: Vec<u64> = ids(&columns).concat();
    assert_eq!(flat.len(), charts.len());
    assert_eq!(
        flat.into_iter().collect::<HashSet<_>>(),
        HashSet::from(charts)
    );
    assert!(columns.iter().all(|column| !column.chart_ids().is_empty()));
}

#[test]
fn a_column_made_after_loading_never_takes_a_kept_columns_id() {
    // Charts 1 to 4 with columns 5 and 6, as an imported layout numbers them: the highest chart
    // id alone says nothing about the columns.
    let saved = vec![
        ChartColumn::new(5, vec![1, 2]),
        ChartColumn::new(6, vec![3, 4]),
    ];
    let mut next_id = 5;
    let mut columns = resolved(Some(&saved), &[1, 2, 3, 4], &mut next_id);
    move_to_new_column(&mut columns, 2, &mut next_id, 2000.0);
    let column_ids: HashSet<u64> = columns.iter().map(|column| column.id).collect();
    assert_eq!(column_ids.len(), columns.len());
}

#[test]
fn columns_saved_with_one_id_are_given_their_own() {
    let saved = vec![ChartColumn::new(5, vec![1]), ChartColumn::new(5, vec![2])];
    let columns = resolved(Some(&saved), &[1, 2], &mut 3);
    assert_ne!(columns[0].id, columns[1].id);
}

#[test]
fn new_charts_get_two_columns_and_then_fill_the_shortest() {
    let (mut columns, mut next_id) = (Vec::new(), 10);
    for chart in 1..=5 {
        place(&mut columns, chart, &mut next_id);
    }
    assert_eq!(ids(&columns), vec![vec![1, 3, 5], vec![2, 4]]);
}

#[test]
fn an_unsized_grid_is_written_as_it_always_was() {
    let mut columns = grid(&[&[1, 2], &[3]]);
    set_widths(&mut columns, &[7, 7]);
    set_row_heights(&mut columns, 100, &[3, 3]);
    assert_eq!(
        serde_json::to_string(&columns).unwrap(),
        r#"[{"id":100,"chart_ids":[1,2]},{"id":101,"chart_ids":[3]}]"#
    );
    assert!(sizes(&columns).is_empty());
}

#[test]
fn sizes_survive_a_round_trip() {
    let mut columns = grid(&[&[1, 2], &[3]]);
    set_widths(&mut columns, &[3, 1]);
    set_row_heights(&mut columns, 100, &[1, 4]);
    let json = serde_json::to_string(&columns).unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<ChartColumn>>(&json).unwrap(),
        columns
    );
    assert_eq!(resolved(Some(&columns), &[1, 2, 3], &mut 1), columns);
}

#[test]
fn heights_stay_with_their_cards() {
    let mut columns = grid(&[&[1, 2, 3], &[4]]);
    set_row_heights(&mut columns, 100, &[10, 20, 30]);

    move_chart(&mut columns, 3, 100, Some(1));
    assert_eq!(columns[0].chart_ids(), [3, 1, 2]);
    assert_eq!(columns[0].row_shares(), [30, 10, 20]);

    remove(&mut columns, 1);
    assert_eq!(columns[0].row_shares(), [30, 20]);

    // A card arriving takes the average of those there.
    move_chart(&mut columns, 4, 100, None);
    assert_eq!(columns[0].row_shares(), [30, 20, 25]);
}

#[test]
fn a_move_that_goes_nowhere_keeps_the_sizes() {
    let mut columns = grid(&[&[1, 2], &[3]]);
    set_widths(&mut columns, &[3, 1]);
    set_row_heights(&mut columns, 100, &[1, 4]);
    let before = columns.clone();
    for (chart, column, above) in [(1, 100, Some(1)), (1, 100, Some(2)), (2, 100, None)] {
        move_chart(&mut columns, chart, column, above);
        assert_eq!(columns, before);
    }
    move_to_new_column(&mut columns, 3, &mut 200, 2000.0);
    assert_eq!(columns, before);
}

#[test]
fn a_new_column_in_a_sized_grid_takes_the_average_width() {
    let mut columns = grid(&[&[1, 2], &[3]]);
    set_widths(&mut columns, &[30, 10]);
    move_to_new_column(&mut columns, 2, &mut 200, 2000.0);
    assert_eq!(column_shares(&columns), [30, 10, 20]);
}

#[test]
fn a_lone_card_takes_its_width_to_the_right_edge() {
    let mut columns = grid(&[&[1], &[2]]);
    set_widths(&mut columns, &[7, 3]);
    move_to_new_column(&mut columns, 1, &mut 200, 2000.0);
    assert_eq!(ids(&columns), [vec![2], vec![1]]);
    assert_eq!(column_shares(&columns), [3, 7]);
}

fn widths_on(total: f32, columns: &[ChartColumn]) -> Vec<f32> {
    spans(total, &column_shares(columns))
        .iter()
        .map(|(from, to)| (to - from).round())
        .collect()
}

#[test]
fn a_new_column_leaves_a_narrowed_one_usable() {
    let mut columns = grid(&[&[1, 2], &[3]]);
    set_widths(&mut columns, &[1520, 400]);
    assert!(can_add_column(1920.0, &columns));
    move_to_new_column(&mut columns, 2, &mut 200, 1920.0);
    let widths = widths_on(1920.0, &columns);
    assert_eq!(widths[1], MIN_COLUMN_WIDTH);
    assert_eq!(widths.iter().sum::<f32>(), 1920.0);
    assert!(widths[0] > widths[2], "{widths:?}");
}

#[test]
fn losing_every_difference_leaves_an_even_grid() {
    let mut columns = grid(&[&[1], &[2]]);
    set_widths(&mut columns, &[3, 1]);
    remove(&mut columns, 2);
    assert!(sizes(&columns).is_empty());
}

#[test]
fn spans_meet_and_fill_the_whole() {
    let spans = spans(1000.0, &[1, 1, 1]);
    assert_eq!(spans[0].0, 0.0);
    assert_eq!(spans[2].1, 1000.0);
    assert_eq!(spans[0].1, spans[1].0);
    assert_eq!(spans[1].1, spans[2].0);
}

#[test]
fn a_drag_trades_room_between_two_neighbours() {
    let after = drag_edge(&[1, 1, 2], 0, 100.0, 1000.0, 50.0);
    let widths: Vec<f32> = spans(1000.0, &after)
        .iter()
        .map(|(from, to)| (to - from).round())
        .collect();
    assert_eq!(widths, [350.0, 150.0, 500.0]);
}

#[test]
fn a_drag_stops_at_the_minimum() {
    let after = drag_edge(&[1, 1], 0, 10_000.0, 1000.0, 280.0);
    let right = spans(1000.0, &after)[1];
    assert!((right.1 - right.0 - 280.0).abs() < 0.5);
}

#[test]
fn a_drag_that_cannot_move_changes_nothing() {
    // No movement, no edge, no room, and a side already under the minimum.
    assert_eq!(drag_edge(&[1, 1], 0, 0.0, 1000.0, 50.0), [1, 1]);
    assert_eq!(drag_edge(&[1, 1], 1, 10.0, 1000.0, 50.0), [1, 1]);
    assert_eq!(drag_edge(&[1, 1], 0, 10.0, 0.0, 50.0), [1, 1]);
    assert_eq!(drag_edge(&[1, 1], 0, 10.0, 400.0, 280.0), [1, 1]);
}

#[test]
fn another_column_needs_room_for_every_column() {
    let mut columns = grid(&[&[1], &[2]]);
    assert!(can_add_column(900.0, &columns));
    assert!(!can_add_column(839.0, &columns));
    // A column dragged narrow is widened when the new one arrives, not a reason to refuse it.
    set_widths(&mut columns, &[3, 1]);
    assert!(can_add_column(900.0, &columns));
}

#[test]
fn widths_are_left_alone_where_nothing_can_or_need_be_widened() {
    assert_eq!(widen_narrow(1200.0, &[2, 1, 1]), [2, 1, 1]);
    assert_eq!(widen_narrow(500.0, &[3, 1]), [3, 1]);
}

#[test]
fn a_drop_lands_above_the_upper_half_and_below_the_lower() {
    let rows = [(0.0, 100.0), (100.0, 300.0)];
    assert_eq!(drop_row(&rows, 10.0), 0);
    assert_eq!(drop_row(&rows, 60.0), 1);
    assert_eq!(drop_row(&rows, 150.0), 1);
    assert_eq!(drop_row(&rows, 250.0), 2);
}

#[test]
fn there_is_one_preset_for_each_count_up_to_six() {
    let counts: Vec<usize> = PRESETS.iter().map(|preset| preset.charts()).collect();
    assert_eq!(counts, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_preset_fills_its_columns_and_widens_the_first_of_an_odd_count() {
    let columns = PRESETS[4].arrange(&[1, 2, 3, 4, 5], &mut 10);
    assert_eq!(ids(&columns), vec![vec![1, 2], vec![3, 4, 5]]);
    assert_eq!(column_shares(&columns), [65, 35]);
    assert!(sizes(&PRESETS[3].arrange(&[1, 2, 3, 4], &mut 10)).is_empty());
}

#[test]
fn a_preset_keeps_the_first_place_for_the_chart_in_hand() {
    let columns = grid(&[&[1, 2], &[3, 4]]);
    assert_eq!(
        PRESETS[2].plan(&columns, Some(4)),
        Plan {
            keep: vec![4, 1, 2],
            close: vec![3],
            missing: 0,
        }
    );
    assert_eq!(
        PRESETS[5].plan(&columns, None),
        Plan {
            keep: vec![1, 2, 3, 4],
            close: vec![],
            missing: 2,
        }
    );
}

#[test]
fn a_grid_is_a_preset_until_it_is_resized() {
    let mut columns = PRESETS[2].arrange(&[1, 2, 3], &mut 10);
    assert!(PRESETS[2].matches(&columns));
    set_widths(&mut columns, &[1, 1]);
    assert!(!PRESETS[2].matches(&columns), "the preset gives widths");
    let mut columns = PRESETS[3].arrange(&[1, 2, 3, 4], &mut 10);
    assert!(PRESETS[3].matches(&columns));
    set_row_heights(&mut columns, 10, &[1, 2]);
    assert!(!PRESETS[3].matches(&columns));
}

#[test]
fn the_chart_after_a_removed_one_is_beside_it() {
    let columns = grid(&[&[1, 2, 3], &[4]]);
    assert_eq!(neighbour(&columns, 2), Some(3));
    assert_eq!(neighbour(&columns, 3), Some(2));
    assert_eq!(neighbour(&columns, 4), Some(1));
    assert_eq!(neighbour(&grid(&[&[1]]), 1), None);
}
