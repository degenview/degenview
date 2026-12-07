use super::*;
use crate::model::Anchor;

fn line(id: u64) -> Drawing {
    Drawing::build(
        crate::model::Tool::TrendLine,
        id,
        &[
            Anchor {
                time_ms: 0,
                price: 1.0,
            },
            Anchor {
                time_ms: 1,
                price: 2.0,
            },
        ],
        crate::model::Tool::TrendLine.default_style(),
    )
    .expect("a trend line")
}

fn inputs<'a>(
    config: &'a IndicatorConfig,
    scripts: &'a [PineInstance],
    drawings: &'a [Drawing],
) -> Inputs<'a> {
    static NO_OVERLAYS: std::sync::OnceLock<OverlayList> = std::sync::OnceLock::new();
    Inputs {
        title: "BTCUSDT",
        source: "Binance",
        indicators: config,
        scripts,
        broker: &[],
        broker_marks: BrokerMarks::default(),
        overlays: NO_OVERLAYS.get_or_init(OverlayList::new),
        drawings,
        price: PriceFormat::AUTO,
    }
}

fn labels(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.label.as_str()).collect()
}

/// A trend line named `name`, so a test can tell rows apart by what they say.
fn named(id: u64, name: &str) -> Drawing {
    let mut line = line(id);
    line.filing_mut().expect("a line is filed").name = name.to_owned();
    line
}

fn drawing_keys(rows: &[Row]) -> Vec<Key> {
    rows.iter()
        .map(|row| row.key)
        .filter(|key| key.item().is_some())
        .collect()
}

#[test]
fn an_empty_chart_lists_only_its_symbol() {
    let config = IndicatorConfig::default();
    let rows = rows(&inputs(&config, &[], &[]), "");
    assert_eq!(labels(&rows), ["Symbol", "BTCUSDT"]);
    assert!(matches!(rows[0].key, Key::Heading(Section::Symbol)));
    assert_eq!(rows[1].key, Key::Symbol);
}

#[test]
fn indicators_scripts_and_drawings_are_listed_in_sections() {
    let mut config = IndicatorConfig::default();
    BuiltIn::Ema.set_applied(&mut config, true);
    BuiltIn::Bollinger.set_applied(&mut config, true);
    BuiltIn::Bollinger.toggle_visible(&mut config);
    let scripts = [PineInstance::new(3, None, "My script", "//@version=6")];
    let drawings = [named(1, "one"), named(2, "two")];
    let rows = rows(&inputs(&config, &scripts, &drawings), "");
    assert_eq!(
        labels(&rows),
        [
            "Symbol",
            "BTCUSDT",
            "Indicators",
            "EMA 20",
            "BB",
            "My script",
            "Drawings",
            "two",
            "one",
        ]
    );
    let bands = rows.iter().find(|row| row.label == "BB").unwrap();
    assert_eq!(bands.shown, Some(false), "hidden by its eye");
    let script = rows.iter().find(|row| row.label == "My script").unwrap();
    assert_eq!(script.key, Key::Indicator(IndicatorKey::Script(3)));
    assert_eq!(script.shown, Some(true));
}

#[test]
fn compared_markets_are_listed_after_the_symbol_in_the_order_the_list_holds_them() {
    use crate::model::overlay::OverlayCommand;
    use degenview_market_core::{DataSource, InstrumentId};
    let config = IndicatorConfig::default();
    let main = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let mut overlays = OverlayList::new();
    let eth = overlays.add(
        &main,
        InstrumentId::new(DataSource::Binance, "ETHUSDT"),
        None,
    );
    let sol = overlays.add(
        &main,
        InstrumentId::new(DataSource::Binance, "SOLUSDT"),
        Some("Solana".into()),
    );
    let (
        crate::model::overlay::AddOutcome::Added(eth),
        crate::model::overlay::AddOutcome::Added(sol),
    ) = (eth, sol)
    else {
        panic!("both added");
    };
    overlays.apply(OverlayCommand::SetVisible(sol, false));
    let drawings = [named(1, "one")];
    let mut input = inputs(&config, &[], &drawings);
    input.overlays = &overlays;
    let rows = rows(&input, "");
    assert_eq!(
        labels(&rows),
        [
            "Symbol",
            "BTCUSDT",
            "Compared symbols",
            "ETHUSDT",
            "Solana",
            "Drawings",
            "one",
        ]
    );
    let row = |key| rows.iter().find(|row| row.key == key).unwrap();
    // Hidden follows the overlay's eye; there is no lock and no tool.
    assert_eq!(row(Key::Overlay(eth)).shown, Some(true));
    assert_eq!(row(Key::Overlay(sol)).shown, Some(false));
    assert_eq!(row(Key::Overlay(sol)).locked, None);
    assert_eq!(row(Key::Overlay(sol)).detail, "Binance");
    assert_eq!(row(Key::Heading(Section::Overlays)).count, 2);
    // The filter finds one by its title or its market, and drops the other sections.
    let found = super::rows(&input, "solana");
    assert_eq!(labels(&found), ["Compared symbols", "Solana"]);
}

#[test]
fn the_statement_marks_the_chart_has_are_listed_under_the_broker_and_can_be_hidden() {
    let config = IndicatorConfig::default();
    let drawings = [named(1, "one")];
    let broker = [BrokerMark::CostBasis, BrokerMark::Trades];
    let mut marks = BrokerMarks::default();
    marks.toggle(BrokerMark::Trades);
    let mut input = inputs(&config, &[], &drawings);
    input.broker = &broker;
    input.broker_marks = marks;
    let rows = rows(&input, "");
    assert_eq!(
        labels(&rows),
        [
            "Symbol",
            "BTCUSDT",
            "Broker",
            "Cost basis",
            "Trades",
            "Drawings",
            "one",
        ]
    );
    let row = |key| rows.iter().find(|row| row.key == key).unwrap();
    assert_eq!(row(Key::Broker(BrokerMark::CostBasis)).shown, Some(true));
    assert_eq!(row(Key::Broker(BrokerMark::Trades)).shown, Some(false));
    // A mark has no lock, no tool and no delete: it is only shown or hidden.
    assert_eq!(row(Key::Broker(BrokerMark::Trades)).locked, None);
    assert_eq!(row(Key::Broker(BrokerMark::Trades)).tool, None);
    assert_eq!(row(Key::Heading(Section::Broker)).count, 2);
    // A mark the chart has no data for is not a row at all.
    assert!(
        !rows
            .iter()
            .any(|row| row.key == Key::Broker(BrokerMark::SoldOptions))
    );
    // The filter finds one by name, and the section goes with it.
    let found = super::rows(&input, "trades");
    assert_eq!(labels(&found), ["Broker", "Trades"]);
}

#[test]
fn drawings_run_topmost_first() {
    let config = IndicatorConfig::default();
    let drawings = [line(10), line(20), line(30)];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    assert_eq!(
        drawing_keys(&rows),
        [Key::Drawing(30), Key::Drawing(20), Key::Drawing(10)]
    );
}

#[test]
fn a_row_says_what_is_the_drawing_s_own_and_not_the_tool_it_was_drawn_with() {
    let config = IndicatorConfig::default();
    let mut worded = line(3);
    worded.set_text("Weekly resistance\nsecond line");
    let drawings = [line(1), named(2, "My level"), worded];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let row = |id| rows.iter().find(|row| row.key == Key::Drawing(id)).unwrap();
    // Nothing of its own: its prices, then its date.
    let price = PriceFormat::AUTO;
    let prices = format!("{} → {}", price.format(1.0), price.format(2.0));
    assert_eq!(row(1).label, prices);
    assert_eq!(row(1).detail, date_of(0));
    assert_eq!(row(2).label, "My level");
    assert_eq!(
        (row(1).name.as_str(), row(2).name.as_str()),
        ("", "My level")
    );
    assert_eq!(row(2).detail, prices);
    assert_eq!(row(3).label, "Weekly resistance");
    assert!(
        rows.iter().all(|row| !row.label.contains("Trend line")),
        "the icon says the type"
    );
    // The type is still what a search can ask for.
    assert_eq!(
        drawing_keys(&super::rows(&inputs(&config, &[], &drawings), "trend")).len(),
        3
    );
}

#[test]
fn a_vertical_line_is_listed_by_its_time_as_its_axis_tag_writes_it() {
    let config = IndicatorConfig::default();
    let anchor = Anchor {
        time_ms: 86_400_000 * 40,
        price: 5.0,
    };
    let tool = Tool::VerticalLine;
    let drawings = [Drawing::build(tool, 1, &[anchor], tool.default_style()).unwrap()];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let row = rows.iter().find(|row| row.key == Key::Drawing(1)).unwrap();
    assert_eq!(row.label, crate::format::timestamp(anchor.time_ms));
    assert_eq!(row.detail, "");
}

/// 4, then group "A" holding 3 and group "B" (2), then 1.
fn nested() -> Vec<Drawing> {
    let mut list = vec![
        named(1, "one"),
        named(2, "two"),
        named(3, "three"),
        named(4, "four"),
    ];
    list = groups::create(&list, &[Item::Drawing(2)], 20, "B").unwrap();
    groups::create(&list, &[Item::Drawing(3), Item::Group(20)], 10, "A").unwrap()
}

#[test]
fn groups_are_rows_with_their_drawings_indented_under_them() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let shown: Vec<(&str, u8)> = rows
        .iter()
        .skip(2)
        .map(|row| (row.label.as_str(), row.depth))
        .collect();
    assert_eq!(
        shown,
        [
            ("Drawings", 0),
            ("four", 0),
            ("A", 0),
            ("three", 1),
            ("B", 1),
            ("two", 2),
            ("one", 0)
        ]
    );
    // The heading counts drawings, not groups.
    assert_eq!(rows[2].count, 4);
    let group = rows.iter().find(|row| row.key == Key::Group(10)).unwrap();
    assert_eq!(group.members, [3, 2]);
    assert_eq!(group.count, 2);
}

#[test]
fn a_group_is_hidden_or_locked_only_when_all_it_holds_is() {
    let config = IndicatorConfig::default();
    let group = |drawings: &[Drawing]| {
        rows(&inputs(&config, &[], drawings), "")
            .into_iter()
            .find(|row| row.key == Key::Group(10))
            .map(|row| (row.shown, row.locked))
            .unwrap()
    };
    let mut drawings = nested();
    assert_eq!(group(&drawings), (Some(true), Some(false)));
    let change = |drawings: &mut Vec<Drawing>, id| {
        let drawing = drawings.iter_mut().find(|d| d.id() == id).unwrap();
        drawing.set_hidden(true);
        drawing.set_locked(true);
    };
    change(&mut drawings, 3);
    assert_eq!(group(&drawings), (Some(true), Some(false)), "part of it");
    change(&mut drawings, 2);
    assert_eq!(group(&drawings), (Some(false), Some(true)));
}

#[test]
fn a_filter_keeps_the_groups_around_a_match_and_all_of_a_matching_group() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let found = rows(&inputs(&config, &[], &drawings), "two");
    assert_eq!(labels(&found), ["Drawings", "A", "B", "two"]);
    // "b" is group B, which is listed with all it holds (the symbol BTCUSDT matches too).
    let found = rows(&inputs(&config, &[], &drawings), "b");
    assert_eq!(labels(&found)[2..], ["Drawings", "A", "B", "two"]);
}

#[test]
fn a_folded_group_hides_what_it_holds_but_not_from_a_search() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let shown = |folded: &[u64], filtering| {
        unfolded(
            &rows,
            &HashSet::new(),
            &folded.iter().copied().collect(),
            filtering,
        )
        .iter()
        .skip(3)
        .map(|row| row.label.as_str())
        .collect::<Vec<_>>()
    };
    assert_eq!(shown(&[10], false), ["four", "A", "one"]);
    assert_eq!(shown(&[20], false), ["four", "A", "three", "B", "one"]);
    assert_eq!(shown(&[10], true).len(), 6);
}

#[test]
fn a_carried_row_lands_beside_a_drawing_or_in_a_group() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let list: Vec<&Row> = rows.iter().collect();
    let at = |label: &str| list.iter().position(|row| row.label == label).unwrap();
    let none = HashSet::new();
    let carried: HashSet<Item> = [Item::Drawing(1)].into();
    let land = |index, fraction| landing(&list, index, fraction, &carried, 0, &none).map(|l| l.0);
    assert_eq!(land(at("three"), 0.2), Some(Place::Above(Item::Drawing(3))));
    assert_eq!(land(at("three"), 0.8), Some(Place::Below(Item::Drawing(3))));
    assert_eq!(land(at("A"), 0.1), Some(Place::Above(Item::Group(10))));
    assert_eq!(land(at("A"), 0.5), Some(Place::Into(10)));
    assert_eq!(land(at("A"), 0.9), Some(Place::Into(10)), "open: inside it");
    let folded: HashSet<u64> = [10].into();
    assert_eq!(
        landing(&list, at("A"), 0.9, &carried, 0, &folded).map(|l| l.0),
        Some(Place::Below(Item::Group(10)))
    );
    assert_eq!(land(list.len(), 0.5), Some(Place::Bottom));
    assert_eq!(
        land(0, 0.5),
        Some(Place::Above(Item::Drawing(4))),
        "over what is above the drawings is the top of them"
    );
    // Not onto itself, nor into what it holds.
    assert_eq!(land(at("one"), 0.2), None);
    let group: HashSet<Item> = [Item::Group(10)].into();
    for label in ["A", "three", "B", "two"] {
        assert_eq!(
            landing(&list, at(label), 0.5, &group, 1, &none),
            None,
            "{label}"
        );
    }
}

/// A drop that would take the carried groups past the limit shows no place to land.
#[test]
fn nothing_lands_where_it_would_nest_too_deep() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let list: Vec<&Row> = rows.iter().collect();
    let into = list.iter().position(|row| row.label == "B").unwrap();
    let carried: HashSet<Item> = [Item::Drawing(1)].into();
    let none = HashSet::new();
    let land = |height| landing(&list, into, 0.5, &carried, height, &none).map(|l| l.0);
    // `B` is inside `A`, so what is put into it is two groups deep already.
    let room = MAX_GROUP_DEPTH as u8 - 2;
    assert_eq!(land(room), Some(Place::Into(20)));
    assert_eq!(land(room + 1), None);
}

#[test]
fn only_what_was_picked_as_a_group_is_one() {
    let config = IndicatorConfig::default();
    let drawings = nested();
    let every = rows(&inputs(&config, &[], &drawings), "");
    // `B` holds one drawing, 2. Selected from the chart it is the drawing.
    let mut picked = Vec::new();
    assert_eq!(targets(&every, &[2], &mut picked), [Item::Drawing(2)]);
    let mut picked = vec![Item::Group(20)];
    assert_eq!(targets(&every, &[2], &mut picked), [Item::Group(20)]);
    // Another selection forgets what was picked.
    assert_eq!(targets(&every, &[1], &mut picked), [Item::Drawing(1)]);
    assert!(picked.is_empty());
    // Taking one drawing out of a picked group leaves the rest, its groups still groups.
    let outer = [Item::Group(10)];
    assert_eq!(without(&every, &outer, Key::Drawing(3)), [Item::Group(20)]);
}

#[test]
fn a_hidden_or_locked_drawing_says_so() {
    let config = IndicatorConfig::default();
    let mut hidden = line(1);
    hidden.set_hidden(true);
    let mut locked = line(2);
    locked.set_locked(true);
    let drawings = [hidden, locked];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let first = rows.iter().find(|r| r.key == Key::Drawing(1)).unwrap();
    let second = rows.iter().find(|r| r.key == Key::Drawing(2)).unwrap();
    assert_eq!((first.shown, first.locked), (Some(false), Some(false)));
    assert_eq!((second.shown, second.locked), (Some(true), Some(true)));
}

#[test]
fn a_drawing_from_a_newer_version_is_listed_by_the_id_it_was_saved_with_and_nothing_else() {
    let config = IndicatorConfig::default();
    let future = Drawing::Unreadable(serde_json::json!({"Spiral": {"id": 9}}));
    let drawings = [line(1), future, line(2)];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let row = rows
        .iter()
        .find(|row| row.key == Key::Drawing(9))
        .expect("listed");
    assert_eq!(row.label, "From a newer version 1");
    assert_eq!(row.detail, "Update DegenView to see it");
    // It cannot be hidden, locked, restyled or given a tool's icon: only deleted.
    assert_eq!((row.shown, row.locked, row.tool), (None, None, None));
    // It sits where it was stacked, and the drawings around it are numbered as before.
    let order: Vec<Key> = rows
        .iter()
        .filter(|row| matches!(row.key, Key::Drawing(_)))
        .map(|row| row.key)
        .collect();
    assert_eq!(order, [Key::Drawing(2), Key::Drawing(9), Key::Drawing(1)]);
    let heading = rows
        .iter()
        .find(|row| row.key == Key::Heading(Section::Drawings))
        .unwrap();
    assert_eq!(heading.count, 3);
    // The filter finds it by what it says.
    let found = super::rows(&inputs(&config, &[], &drawings), "newer version");
    assert_eq!(labels(&found), ["Drawings", "From a newer version 1"]);
}

#[test]
fn rulers_and_rows_that_are_not_drawings_are_not_objects() {
    let config = IndicatorConfig::default();
    let ruler = Drawing::Ruler {
        id: 1,
        a: Anchor {
            time_ms: 0,
            price: 1.0,
        },
        b: Anchor {
            time_ms: 1,
            price: 2.0,
        },
    };
    // No id: not a drawing a newer version made, just something stored.
    let junk = Drawing::Unreadable(serde_json::json!("garbage"));
    let drawings = [ruler, junk];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    assert_eq!(labels(&rows), ["Symbol", "BTCUSDT"]);
}

#[test]
fn headings_count_their_section_and_drawings_carry_their_tool() {
    let mut config = IndicatorConfig::default();
    BuiltIn::Ema.set_applied(&mut config, true);
    let drawings = [line(1), line(2)];
    let rows = rows(&inputs(&config, &[], &drawings), "");
    let count = |section| {
        rows.iter()
            .find(|row| row.key == Key::Heading(section))
            .map(|row| row.count)
    };
    assert_eq!(count(Section::Symbol), Some(1));
    assert_eq!(count(Section::Indicators), Some(1));
    assert_eq!(count(Section::Drawings), Some(2));
    let drawing = rows.iter().find(|r| r.key == Key::Drawing(1)).unwrap();
    assert_eq!(drawing.tool, Some(Tool::TrendLine));
    // A filter narrows the rows but a heading still reports what the section holds.
    let filtered = super::rows(&inputs(&config, &[], &drawings), "ema");
    assert!(
        filtered
            .iter()
            .all(|row| row.key != Key::Heading(Section::Drawings))
    );
}

#[test]
fn a_drop_takes_the_place_of_the_row_it_lands_on() {
    let keys: Vec<Key> = (1..=4).map(Key::Drawing).collect();
    // Gaps are numbered 0 (above the first) to 4 (below the last).
    assert_eq!(drop_over(&keys, Key::Drawing(3), 0), Some(Key::Drawing(1)));
    assert_eq!(drop_over(&keys, Key::Drawing(3), 1), Some(Key::Drawing(2)));
    assert_eq!(drop_over(&keys, Key::Drawing(1), 4), Some(Key::Drawing(4)));
    assert_eq!(drop_over(&keys, Key::Drawing(1), 3), Some(Key::Drawing(3)));
    // The two gaps beside a row leave it where it is, as does a row that is not listed.
    assert_eq!(drop_over(&keys, Key::Drawing(3), 2), None);
    assert_eq!(drop_over(&keys, Key::Drawing(3), 3), None);
    assert_eq!(drop_over(&keys, Key::Drawing(9), 0), None);
    // Past the end is the end.
    assert_eq!(drop_over(&keys, Key::Drawing(1), 99), Some(Key::Drawing(4)));
    assert_eq!(drop_over(&[], Key::Drawing(1), 0), None);
}

#[test]
fn overlays_and_scripts_move_among_their_own_kind_and_readable_drawings_in_the_tree() {
    let config = IndicatorConfig::default();
    let mut with_ema = config;
    BuiltIn::Ema.set_applied(&mut with_ema, true);
    let scripts = [
        PineInstance::new(3, None, "One", "//@version=6"),
        PineInstance::new(4, None, "Two", "//@version=6"),
    ];
    let future = Drawing::Unreadable(serde_json::json!({"Spiral": {"id": 9}}));
    let drawings = [line(1), future, line(2)];
    let rows = rows(&inputs(&with_ema, &scripts, &drawings), "");
    let row = |key| rows.iter().find(|row| row.key == key).unwrap();

    assert_eq!(
        siblings(&rows, Key::Indicator(IndicatorKey::Script(4))),
        [
            Key::Indicator(IndicatorKey::Script(3)),
            Key::Indicator(IndicatorKey::Script(4))
        ],
        "the built-in indicator is not among them"
    );
    assert!(siblings(&rows, Key::Drawing(1)).is_empty(), "see `landing`");
    assert!(draggable(row(Key::Drawing(1))));
    assert!(!draggable(row(Key::Drawing(9))), "from a newer version");
    assert!(draggable(row(Key::Indicator(IndicatorKey::Script(3)))));
    assert!(!draggable(row(Key::Indicator(IndicatorKey::BuiltIn(
        BuiltIn::Ema
    )))));
    assert!(!draggable(row(Key::Symbol)));
    assert!(!draggable(row(Key::Heading(Section::Drawings))));
    assert!(siblings(&rows, Key::Symbol).is_empty());
}

#[test]
fn the_filter_keeps_matches_and_drops_empty_sections() {
    let mut config = IndicatorConfig::default();
    BuiltIn::Ema.set_applied(&mut config, true);
    let drawings = [named(1, "Trend line 1")];
    let rows = rows(&inputs(&config, &[], &drawings), "ema");
    assert_eq!(labels(&rows), ["Indicators", "EMA 20"]);
    let rows = super::rows(&inputs(&config, &[], &drawings), "TREND");
    assert_eq!(labels(&rows), ["Drawings", "Trend line 1"]);
    let none = super::rows(&inputs(&config, &[], &drawings), "zzz");
    assert!(none.is_empty());
    // Spaces around the filter do not matter.
    let spaced = super::rows(&inputs(&config, &[], &drawings), "  ema ");
    assert_eq!(labels(&spaced), ["Indicators", "EMA 20"]);
}

/// How long the tree takes to list a heavily drawn chart, which it does every frame. Run with
/// `--release -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement to read, not a check"]
fn listing_many_drawings_cost() {
    let config = IndicatorConfig::default();
    for (count, vertices) in [(300_u64, 2_usize), (300, 600), (1_000, 600)] {
        let mut drawings: Vec<Drawing> = (1..=count)
            .map(|id| {
                if id % 3 == 0 {
                    let points: Vec<Anchor> = (0..vertices)
                        .map(|index| Anchor {
                            time_ms: index as i64,
                            price: index as f64,
                        })
                        .collect();
                    Drawing::build(Tool::Brush, id, &points, Tool::Brush.default_style())
                        .expect("a stroke")
                } else {
                    line(id)
                }
            })
            .collect();
        for (group, chunk) in (1..=count).collect::<Vec<_>>().chunks(20).enumerate() {
            let items: Vec<Item> = chunk.iter().copied().map(Item::Drawing).collect();
            drawings = groups::create(&drawings, &items, 10_000 + group as u64, "G").unwrap();
        }
        let started = std::time::Instant::now();
        let mut listed = 0;
        for _ in 0..50 {
            listed = rows(&inputs(&config, &[], &drawings), "").len();
        }
        println!(
            "{count} drawings ({vertices}-point strokes), {listed} rows: {:?} per frame",
            started.elapsed() / 50
        );
    }
}
