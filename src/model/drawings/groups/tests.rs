use super::*;
use crate::model::drawings::filing::{GroupTag, MAX_GROUP_DEPTH};
use crate::model::drawings::{Anchor, DrawingCommand, Tool, apply_commands};

fn line(id: u64) -> Drawing {
    let at = |time_ms, price| Anchor { time_ms, price };
    Drawing::build(
        Tool::TrendLine,
        id,
        &[at(0, 1.0), at(1, 2.0)],
        Tool::TrendLine.default_style(),
    )
    .expect("a trend line")
}

/// Drawings 1 to `count`, bottom first, so the tree reads them `count` down to 1.
fn lines(count: u64) -> Vec<Drawing> {
    (1..=count).map(line).collect()
}

/// The tree as text, topmost first: `name[…]` for a group.
fn shape(drawings: &[Drawing]) -> String {
    fn walk(nodes: &[Node]) -> String {
        nodes
            .iter()
            .map(|node| match node {
                Node::Drawing(drawing) => drawing.stored_id().to_string(),
                Node::Group(group) => format!("{}[{}]", group.name, walk(&group.children)),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    walk(&build(drawings))
}

fn drawing(id: u64) -> Item {
    Item::Drawing(id)
}

#[test]
fn an_ungrouped_list_is_its_own_tree() {
    let list = lines(3);
    assert_eq!(shape(&list), "3 2 1");
    assert_eq!(flatten(build(&list)), list);
}

#[test]
fn a_group_gathers_its_drawings_where_the_topmost_of_them_stood() {
    // 5 4 3 2 1: group 4 and 2, as picked in any order.
    let grouped = create(&lines(5), &[drawing(2), drawing(4)], 10, "A").unwrap();
    assert_eq!(shape(&grouped), "5 A[4 2] 3 1");
    // Bottom first, the group's drawings follow one another.
    let ids: Vec<u64> = grouped.iter().map(Drawing::id).collect();
    assert_eq!(ids, [1, 3, 2, 4, 5]);
    assert!(create(&lines(2), &[drawing(9)], 10, "A").is_none());
}

#[test]
fn groups_nest_and_a_group_made_inside_a_group_stays_in_it() {
    let inner = create(&lines(4), &[drawing(4), drawing(3)], 10, "A").unwrap();
    let outer = create(&inner, &[Item::Group(10), drawing(1)], 20, "B").unwrap();
    assert_eq!(shape(&outer), "B[A[4 3] 1] 2");
    let deeper = create(&outer, &[drawing(3)], 30, "C").unwrap();
    assert_eq!(shape(&deeper), "B[A[4 C[3]] 1] 2");
}

#[test]
fn a_group_left_with_nothing_is_gone_at_every_level() {
    let one = create(&lines(3), &[drawing(3)], 10, "A").unwrap();
    let mut two = create(&one, &[Item::Group(10)], 20, "B").unwrap();
    assert_eq!(shape(&two), "B[A[3]] 2 1");
    assert!(apply_commands(&mut two, vec![DrawingCommand::Remove(3)]));
    assert_eq!(shape(&two), "2 1");
}

#[test]
fn moving_into_a_group_puts_it_at_the_top_of_it() {
    let start = create(&lines(4), &[drawing(4), drawing(3)], 10, "A").unwrap();
    let moved = move_to(&start, &[drawing(1)], Place::Into(10)).unwrap();
    assert_eq!(shape(&moved), "A[1 4 3] 2");
    // Above or below a drawing means into its group.
    let beside = move_to(&start, &[drawing(1)], Place::Below(drawing(4))).unwrap();
    assert_eq!(shape(&beside), "A[4 1 3] 2");
    // Above or below the group itself is beside it.
    let out = move_to(&start, &[drawing(3)], Place::Above(Item::Group(10))).unwrap();
    assert_eq!(shape(&out), "3 A[4] 2 1");
    let down = move_to(&start, &[drawing(4)], Place::Bottom).unwrap();
    assert_eq!(shape(&down), "A[3] 2 1 4");
}

#[test]
fn moving_the_last_drawing_out_removes_the_group() {
    let start = create(&lines(3), &[drawing(2)], 10, "A").unwrap();
    let out = move_to(&start, &[drawing(2)], Place::Bottom).unwrap();
    assert_eq!(shape(&out), "3 1 2");
}

#[test]
fn a_group_cannot_move_into_itself_or_what_it_holds() {
    let inner = create(&lines(3), &[drawing(3)], 10, "A").unwrap();
    let outer = create(&inner, &[Item::Group(10), drawing(2)], 20, "B").unwrap();
    let group = [Item::Group(20)];
    assert!(move_to(&outer, &group, Place::Into(20)).is_none());
    assert!(move_to(&outer, &group, Place::Into(10)).is_none());
    assert!(move_to(&outer, &group, Place::Above(drawing(3))).is_none());
    // The other way round is fine: the inner one comes out.
    let out = move_to(&outer, &[Item::Group(10)], Place::Bottom).unwrap();
    assert_eq!(shape(&out), "B[2] 1 A[3]");
}

#[test]
fn moving_several_keeps_their_order_and_drops_what_a_chosen_group_holds() {
    let start = create(&lines(4), &[drawing(4), drawing(3)], 10, "A").unwrap();
    let moved = move_to(
        &start,
        &[drawing(1), Item::Group(10), drawing(3)],
        Place::Above(drawing(2)),
    )
    .unwrap();
    assert_eq!(shape(&moved), "A[4 3] 1 2");
}

#[test]
fn a_selection_stands_for_the_groups_it_holds_whole() {
    let inner = create(&lines(5), &[drawing(5), drawing(4)], 10, "A").unwrap();
    let outer = create(&inner, &[Item::Group(10), drawing(3)], 20, "B").unwrap();
    assert_eq!(items_of(&outer, &[5, 4, 3]), [Item::Group(20)]);
    assert_eq!(items_of(&outer, &[5, 4, 1]), [Item::Group(10), drawing(1)]);
    assert_eq!(items_of(&outer, &[5, 3]), [drawing(5), drawing(3)]);
}

#[test]
fn a_copy_carries_only_the_groups_it_takes_whole() {
    let inner = create(&lines(3), &[drawing(3), drawing(2)], 10, "A").unwrap();
    let outer = create(&inner, &[Item::Group(10), drawing(1)], 20, "B").unwrap();
    let part = carried(&outer, &[3, 2]);
    assert_eq!(shape(&part), "A[3 2]");
    assert_eq!(shape(&carried(&outer, &[3])), "3");
    assert_eq!(shape(&carried(&outer, &[3, 2, 1])), "B[A[3 2] 1]");
}

#[test]
fn names_are_numbered_past_those_taken() {
    let name = |n: usize| format!("Group {n}");
    assert_eq!(free_name(&lines(1), name), "Group 1");
    let one = create(&lines(3), &[drawing(3)], 10, "Group 1").unwrap();
    let two = create(&one, &[drawing(2)], 20, "Group 3").unwrap();
    assert_eq!(free_name(&two, name), "Group 2");
}

#[test]
fn renaming_a_group_renames_it_on_every_drawing_in_it() {
    let start = create(&lines(3), &[drawing(3), drawing(2)], 10, "A").unwrap();
    let renamed = rename(&start, 10, "  Levels\n");
    assert_eq!(shape(&renamed), "Levels[3 2] 1");
    assert_eq!(
        rename(&renamed, 10, "   "),
        renamed,
        "an empty name keeps it"
    );
}

#[test]
fn drawings_that_disagree_about_a_group_follow_the_topmost() {
    // As two computers' edits merge: one renamed the group, the other added to it.
    let mut list = create(&lines(3), &[drawing(3), drawing(1)], 10, "Old").unwrap();
    list.iter_mut()
        .find(|d| d.id() == 3)
        .and_then(Drawing::filing_mut)
        .unwrap()
        .groups[0]
        .name = "New".into();
    // One member sits apart, as an appended record would.
    list.sort_by_key(Drawing::id);
    normalize(&mut list);
    assert_eq!(shape(&list), "2 New[3 1]");
    let names: Vec<&str> = list
        .iter()
        .filter_map(Drawing::filing)
        .flat_map(|filing| filing.groups.iter().map(|g| g.name.as_str()))
        .collect();
    assert_eq!(names, ["New", "New"]);
}

#[test]
fn reordering_steps_over_a_group_and_stays_inside_one() {
    let mut list = create(&lines(4), &[drawing(3), drawing(2)], 10, "A").unwrap();
    assert_eq!(shape(&list), "4 A[3 2] 1");
    assert!(restack(&mut list, &[1], 1));
    assert_eq!(shape(&list), "4 1 A[3 2]");
    assert!(restack(&mut list, &[3], -1));
    assert_eq!(shape(&list), "4 1 A[2 3]");
    assert!(!restack(&mut list, &[3], -1), "the bottom of its group");
    assert!(!restack(&mut list, &[9], 1));
}

#[test]
fn an_edit_from_an_older_copy_does_not_refile_the_drawing() {
    let start = create(&lines(2), &[drawing(2)], 10, "A").unwrap();
    let mut list = start.clone();
    let mut stale = line(2);
    stale.set_hidden(true);
    assert!(apply_commands(
        &mut list,
        vec![DrawingCommand::Replace {
            id: 2,
            drawing: stale
        }]
    ));
    assert_eq!(shape(&list), "A[2] 1");
    assert!(list.iter().any(|d| d.id() == 2 && d.hidden()));
}

#[test]
fn a_copy_of_a_grouped_drawing_joins_the_group_where_it_is() {
    let mut list = create(&lines(3), &[drawing(1)], 10, "A").unwrap();
    assert_eq!(shape(&list), "3 2 A[1]");
    let copy = list
        .iter()
        .find(|d| d.id() == 1)
        .unwrap()
        .clone()
        .with_id(4);
    assert!(apply_commands(&mut list, vec![DrawingCommand::Add(copy)]));
    assert_eq!(shape(&list), "3 2 A[4 1]");
}

#[test]
fn only_a_filed_drawing_is_written_in_the_newer_format_and_it_reads_back() {
    use crate::model::drawings::market::MarketDrawings;
    use crate::model::drawings::{FILED_FORMAT, MARKET_FORMAT};

    let mut list = create(&lines(2), &[drawing(2)], 10, "Levels").unwrap();
    list[1].filing_mut().unwrap().name = "Weekly high".into();
    let mut stored = MarketDrawings::default();
    stored.put("BINANCE:BTCUSDT", list.clone());
    let json = serde_json::to_value(&stored).unwrap();
    let since: Vec<u64> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["Shape"]["since"].as_u64().unwrap())
        .collect();
    assert_eq!(since, [u64::from(MARKET_FORMAT), u64::from(FILED_FORMAT)]);
    assert!(json[0]["Shape"].get("filing").is_none());
    let back: MarketDrawings = serde_json::from_value(json).unwrap();
    assert_eq!(back.get("BINANCE:BTCUSDT"), &list[..]);
}

#[test]
fn a_drawing_added_to_a_group_elsewhere_joins_it_where_the_group_is() {
    let list = create(&lines(3), &[drawing(2), drawing(1)], 10, "A").unwrap();
    assert_eq!(shape(&list), "3 A[2 1]");
    // Another computer's copy of a member arrives on top of everything.
    let mut merged = list.clone();
    merged.push(merged[1].clone().with_id(4));
    normalize(&mut merged);
    assert_eq!(shape(&merged), "3 A[4 2 1]", "3 stays in front");
}

#[test]
fn a_selection_moves_in_the_stack_as_it_is_a_group_as_one_block() {
    let list = create(&lines(3), &[drawing(2), drawing(1)], 10, "A").unwrap();
    assert_eq!(shape(&list), "3 A[2 1]");
    let moved = |ids: &[u64], step| {
        let mut list = list.clone();
        restack(&mut list, ids, step);
        shape(&list)
    };
    // Both members selected: the group moves, and they keep their order.
    assert_eq!(moved(&[2, 1], 1), "A[2 1] 3");
    assert_eq!(moved(&[2, 1], i32::MAX / 2), "A[2 1] 3");
    assert_eq!(moved(&[2, 1], -1), "3 A[2 1]");
    // Loose drawings keep their order among themselves too.
    let mut loose = lines(4);
    restack(&mut loose, &[4, 3], 1);
    assert_eq!(shape(&loose), "4 3 2 1", "already in front");
    restack(&mut loose, &[2, 1], 1);
    assert_eq!(shape(&loose), "4 2 1 3");
    restack(&mut loose, &[2, 1], i32::MIN / 2);
    assert_eq!(shape(&loose), "4 3 2 1");
}

#[test]
fn a_name_read_from_outside_is_cut_to_what_could_have_been_typed() {
    use crate::model::drawings::filing::MAX_NAME_CHARS;
    let mut long = lines(1);
    let filing = long[0].filing_mut().unwrap();
    filing.name = format!("one\ntwo{}", "x".repeat(1_000));
    let json = serde_json::to_value(&long[0]).unwrap();
    let back: Vec<Drawing> =
        crate::model::drawings::lenient::deserialize(serde_json::json!([json])).unwrap();
    let name = &back[0].filing().unwrap().name;
    assert!(!name.contains('\n'));
    assert_eq!(name.chars().count(), MAX_NAME_CHARS);
}

/// A small generator: the same sequence every run, so a failure can be run again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % sides.max(1)
    }
}

/// Every item of a tree, groups and drawings.
fn items(nodes: &[Node], out: &mut Vec<Item>) {
    for node in nodes {
        out.push(node.item());
        if let Node::Group(group) = node {
            items(&group.children, out);
        }
    }
}

/// What must hold of a list after any change: the same drawings as expected, each group one
/// block with one name and one place, none empty, and nothing left to normalize or to lose
/// by saving.
fn assert_sound(list: &[Drawing], expected: &std::collections::BTreeSet<u64>, context: &str) {
    let ids: Vec<u64> = list.iter().map(Drawing::id).collect();
    let unique: std::collections::BTreeSet<u64> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "a drawing twice: {context}");
    assert_eq!(&unique, expected, "drawings lost or made: {context}");
    let mut again = list.to_vec();
    normalize(&mut again);
    assert_eq!(again, list, "not normalized: {context}");
    assert_eq!(
        flatten(build(list)),
        list,
        "the tree is not the list: {context}"
    );
    let mut seen: std::collections::HashMap<u64, Vec<GroupTag>> = Default::default();
    for drawing in list {
        let path = &drawing.filing().unwrap().groups;
        for depth in 0..path.len() {
            let known = seen
                .entry(path[depth].id)
                .or_insert_with(|| path[..=depth].to_vec());
            assert_eq!(known, &path[..=depth], "one group, two places: {context}");
        }
    }
    for id in seen.keys() {
        let at: Vec<usize> = (0..list.len())
            .filter(|index| list[*index].filing().unwrap().is_in(*id))
            .collect();
        assert_eq!(
            at.last().unwrap() - at[0] + 1,
            at.len(),
            "a group in two pieces: {context}"
        );
    }
}

#[test]
fn any_run_of_changes_keeps_every_drawing_and_every_group_whole() {
    use crate::model::drawings::market::MarketDrawings;
    for seed in 0..300_u64 {
        let mut dice = Dice(seed + 1);
        let mut list = lines(8);
        let mut expected: std::collections::BTreeSet<u64> = (1..=8).collect();
        let mut next_id = 9;
        let mut next_group = 100;
        for step in 0..40 {
            let mut all = Vec::new();
            items(&build(&list), &mut all);
            let pick = |dice: &mut Dice| all[dice.roll(all.len())];
            let some_ids: Vec<u64> = list
                .iter()
                .map(Drawing::id)
                .filter(|_| dice.roll(3) == 0)
                .collect();
            let operation = if all.is_empty() { 6 } else { dice.roll(8) };
            match operation {
                0 => {
                    let chosen = [pick(&mut dice), pick(&mut dice)];
                    if let Some(grouped) = create(&list, &chosen, next_group, "G") {
                        list = grouped;
                    }
                    next_group += 1;
                }
                1 => {
                    let target = pick(&mut dice);
                    let place = match (dice.roll(4), target) {
                        (0, _) => Place::Bottom,
                        (1, Item::Group(id)) => Place::Into(id),
                        (2, _) => Place::Above(target),
                        _ => Place::Below(target),
                    };
                    let chosen = items_of(&list, &some_ids);
                    if let Some(moved) = move_to(&list, &chosen, place) {
                        list = moved;
                    }
                }
                2 => {
                    let step = [1, -1, i32::MAX / 2, i32::MIN / 2][dice.roll(4)];
                    restack(&mut list, &some_ids, step);
                }
                3 => {
                    let gone: Vec<DrawingCommand> = some_ids
                        .iter()
                        .copied()
                        .map(DrawingCommand::Remove)
                        .collect();
                    for id in &some_ids {
                        expected.remove(id);
                    }
                    apply_commands(&mut list, gone);
                }
                4 => {
                    if let Item::Group(id) = pick(&mut dice) {
                        list = rename(&list, id, "Renamed");
                    }
                }
                5 => {
                    // A duplicate, then a save and a load.
                    if let Some(copy) = list.get(dice.roll(list.len())).cloned() {
                        apply_commands(&mut list, vec![DrawingCommand::Add(copy.with_id(next_id))]);
                        expected.insert(next_id);
                        next_id += 1;
                    }
                }
                6 => {
                    apply_commands(&mut list, vec![DrawingCommand::Add(line(next_id))]);
                    expected.insert(next_id);
                    next_id += 1;
                }
                _ => {
                    // Another computer's order: shuffled, then normalized as a load does.
                    for index in (1..list.len()).rev() {
                        list.swap(index, dice.roll(index + 1));
                    }
                    normalize(&mut list);
                }
            }
            let context = format!("seed {seed}, step {step}, operation {operation}");
            assert_sound(&list, &expected, &context);
            let mut stored = MarketDrawings::default();
            stored.put("BINANCE:BTCUSDT", list.clone());
            let back: MarketDrawings =
                serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();
            assert_eq!(back.get("BINANCE:BTCUSDT"), &list[..], "{context}");
        }
    }
}

/// Wraps `item` in `count` groups one inside another, numbered from `first` (the innermost).
fn wrapped(mut list: Vec<Drawing>, mut item: Item, first: u64, count: u64) -> Vec<Drawing> {
    for id in first..first + count {
        list = create(&list, &[item], id, "G").expect("within the limit");
        item = Item::Group(id);
    }
    list
}

fn depth_of(list: &[Drawing], id: u64) -> usize {
    let found = list.iter().find(|d| d.id() == id).expect("drawing");
    found.filing().expect("filing").groups.len()
}

/// Refused whole: past the limit the innermost groups would be lost when the list is written.
#[test]
fn nothing_is_nested_past_the_limit() {
    let deepest = MAX_GROUP_DEPTH as u64 - 1;
    // Drawing 1 in 49 groups (innermost 100), drawing 2 in two (outermost 201), 3 in one (300).
    let list = wrapped(lines(3), drawing(1), 100, deepest);
    let list = wrapped(list, drawing(2), 200, 2);
    let list = wrapped(list, drawing(3), 300, 1);
    let two = [Item::Group(201)];
    for place in [
        Place::Into(100),
        Place::Above(drawing(1)),
        Place::Below(drawing(1)),
    ] {
        assert_eq!(move_to(&list, &two, place), None, "{place:?}");
    }
    assert_eq!(
        create(
            &list,
            &[Item::Group(100 + deepest - 1), drawing(2)],
            400,
            "G"
        ),
        None
    );

    // One level still fits, and then not one more.
    let full = move_to(&list, &[Item::Group(300)], Place::Into(100)).expect("the fiftieth level");
    assert_eq!(depth_of(&full, 3), MAX_GROUP_DEPTH);
    assert_eq!(create(&full, &[drawing(3)], 401, "G"), None);
}
