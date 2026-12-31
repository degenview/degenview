use super::*;
use crate::model::BuiltIn;
use crate::model::drawings::synced::{FIRST_ID, Reach};
use crate::model::tradingview::drawing::RawDrawing;
use crate::model::tradingview::{fixtures, parse};
use degenview_market_core::{DataSource, InstrumentId};

fn library() -> Library {
    parse::library(fixtures::documents())
}

fn market(source: DataSource, symbol: &str) -> Market {
    Market {
        source,
        symbol: symbol.into(),
        name: symbol.into(),
        image_url: None,
    }
}

fn symbol(text: &str) -> TvSymbol {
    TvSymbol::read(text).unwrap()
}

fn mapped() -> Mappings {
    let mut mappings = Mappings::default();
    mappings.found(
        symbol("BINANCE:BTCUSDT"),
        Match::Exact(market(DataSource::Binance, "BTCUSDT")),
    );
    mappings.found(
        symbol("OKX:ETHUSDT"),
        Match::Exact(market(DataSource::Okx, "ETH-USDT")),
    );
    mappings.found(
        symbol("BITFINEX:ETHUSD"),
        Match::Substitute(market(DataSource::Coinbase, "ETH-USD")),
    );
    mappings.found(symbol("NOPE:XYZ"), Match::Unmatched(Unmatched::Venue));
    mappings
}

fn built(mappings: &Mappings) -> Plan {
    let library = library();
    plan(
        &library,
        &Selection::all(&library),
        mappings,
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    )
}

#[test]
fn a_layout_becomes_charts_in_its_grid_with_their_drawings() {
    let plan = built(&mapped());
    let layout = &plan.layouts[0];
    assert_eq!(layout.name, "Majors");
    assert_eq!(layout.charts.len(), 2);
    assert_eq!(layout.columns.len(), 2);
    assert_eq!(layout.timeframe, Timeframe::MINUTE_5);
    assert_eq!(layout.intervals(), [Timeframe::MINUTE_5, Timeframe::HOUR_1]);
    // Each chart keeps its interval: the first is the shared one, the second its own.
    assert_eq!(layout.charts[0].timeframe, None);
    assert_eq!(layout.charts[1].timeframe, Some(Timeframe::HOUR_1));
    assert!(
        !layout.sync().timeframe,
        "linking would put them back on one"
    );
    assert!(layout.left_out.contains(&LeftOut::HiddenCharts(1)));
    let btc = &layout.charts[0];
    assert_eq!(btc.source, DataSource::Binance);
    assert_eq!(btc.overlays.len(), 1);
    assert_eq!(btc.pine_instances.len(), 1, "RSI is the bundled script");
    let key = InstrumentId::new(DataSource::Binance, "BTCUSDT").key();
    assert_eq!(btc.drawings.get(&key).len(), 2);
    assert_eq!(layout.drawings, 2);
    assert!(!BuiltIn::Volume.applied(&btc.indicators));
}

#[test]
fn a_chart_with_no_market_is_left_out_and_so_are_its_drawings() {
    let mut mappings = mapped();
    mappings.skip(&symbol("BINANCE:BTCUSDT"));
    let layout = built(&mappings).layouts.remove(0);
    assert_eq!(layout.charts.len(), 1);
    assert!(layout.left_out.contains(&LeftOut::Chart {
        symbol: symbol("BINANCE:BTCUSDT"),
        count: 1,
    }));
    assert!(layout.left_out.contains(&LeftOut::DrawingsOfMarket {
        symbol: symbol("BINANCE:BTCUSDT"),
        count: 2,
    }));
    assert_eq!(layout.drawings, 0);
}

#[test]
fn watchlists_keep_sections_and_count_what_has_no_market() {
    let plan = built(&mapped());
    let list = &plan.watchlists[0];
    assert_eq!(list.list.name, "Coins");
    assert_eq!(list.markets, 1);
    assert_eq!(list.list.sections().count(), 1);
    assert_eq!(list.left_out, [LeftOut::Markets(1)]);
}

#[test]
fn names_in_use_are_never_taken_over() {
    let library = library();
    let taken = Taken {
        drawings: Default::default(),
        layouts: vec!["majors".into()],
        watchlists: vec!["Coins".into(), "Coins 2".into()],
        scripts: vec!["My bands".into()],
    };
    let plan = plan(
        &library,
        &Selection::all(&library),
        &mapped(),
        &Default::default(),
        &taken,
        &ChartAppearance::default(),
    );
    assert_eq!(plan.layouts[0].name, "Majors 2");
    assert_eq!(plan.watchlists[0].list.name, "Coins 3");
    assert_eq!(plan.scripts[0].name, "My bands 2");
}

/// APFS takes a precomposed and a decomposed accent for one name: the preview must say the name
/// the library will give.
#[test]
fn a_script_is_numbered_past_a_name_spelt_another_way() {
    let mut library = library();
    library.scripts[0].name = "Caf\u{e9}".into();
    let mut second = library.scripts[0].clone();
    second.id = "again".into();
    second.name = "Cafe\u{301}".into();
    library.scripts.push(second);
    let taken = Taken {
        drawings: Default::default(),
        scripts: vec!["cafe\u{301}".into()],
        ..Taken::default()
    };
    let plan = plan(
        &library,
        &Selection::all(&library),
        &mapped(),
        &Default::default(),
        &taken,
        &ChartAppearance::default(),
    );
    assert_eq!(plan.scripts[0].name, "Caf\u{e9} 2");
    assert_eq!(plan.scripts[1].name, "Cafe\u{301} 3");
}

#[test]
fn the_symbols_asked_about_are_those_of_what_is_chosen() {
    let library = library();
    let mut selection = Selection::all(&library);
    selection.layouts.clear();
    let only_list: Vec<String> = selection
        .symbols(&library)
        .iter()
        .map(|(symbol, _)| symbol.to_string())
        .collect();
    assert_eq!(only_list, ["BINANCE:BTCUSDT", "NOPE:XYZ"]);
    let all = Selection::all(&library).symbols(&library);
    let btc = &all
        .iter()
        .find(|(s, _)| s.as_str() == "BINANCE:BTCUSDT")
        .unwrap()
        .1;
    assert_eq!((btc.charts, btc.drawings, btc.watchlists), (1, 2, 1));
}

#[test]
fn a_choice_stands_over_the_search_until_reset() {
    let mut mappings = Mappings::default();
    let btc = symbol("BINANCE:BTCUSDT");
    mappings.skip(&btc);
    mappings.found(
        btc.clone(),
        Match::Exact(market(DataSource::Binance, "BTCUSDT")),
    );
    assert_eq!(*mappings.status(&btc), Match::Skipped);
    mappings.reset(&btc);
    assert!(mappings.market(&btc).is_some());
}

#[test]
fn a_chart_left_out_leaves_no_hole_in_the_grid() {
    let mut mappings = mapped();
    mappings.skip(&symbol("BINANCE:BTCUSDT"));
    let layout = built(&mappings).layouts.remove(0);
    assert_eq!(layout.columns.len(), 1);
    assert_eq!(layout.columns[0].chart_ids(), [layout.charts[0].id]);
}

#[test]
fn reading_again_keeps_what_was_left_out_and_decided() {
    let before = library();
    let mut selection = Selection::all(&before);
    selection.scripts.clear();
    let mut after = before.clone();
    let mut new_list = after.watchlists[0].clone();
    new_list.id = "99".into();
    after.watchlists.push(new_list);
    let carried = selection.carried_to(&before, &after);
    assert!(carried.scripts.is_empty());
    assert!(carried.watchlists.contains("99"));

    let mut mappings = mapped();
    mappings.skip(&symbol("BINANCE:BTCUSDT"));
    let kept = mappings.decisions();
    assert_eq!(*kept.status(&symbol("BINANCE:BTCUSDT")), Match::Skipped);
    assert_eq!(*kept.status(&symbol("OKX:ETHUSDT")), Match::Searching);
}

#[test]
fn drawings_on_a_market_no_chart_opens_on_are_said_to_be_there() {
    let mut library = library();
    let line = fixtures::drawing(
        "elsewhere",
        "LineToolTrendLine",
        "COINBASE:BTCUSD",
        serde_json::json!({}),
        &[(0, 1.0), (1, 2.0)],
    );
    library.layouts[0]
        .drawings
        .push(crate::model::tradingview::drawing::RawDrawing::read("elsewhere", &line).unwrap());
    let mut mappings = mapped();
    mappings.found(
        symbol("COINBASE:BTCUSD"),
        Match::Exact(market(DataSource::Coinbase, "BTC-USD")),
    );
    let layout = plan(
        &library,
        &Selection::all(&library),
        &mappings,
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    )
    .layouts
    .remove(0);
    assert!(
        layout.left_out.contains(&LeftOut::OtherMarket {
            source: DataSource::Coinbase,
            symbol: "BTC-USD".into(),
            count: 1,
        }),
        "{:?}",
        layout.left_out
    );
}

#[test]
fn a_layout_whose_charts_have_no_market_keeps_the_drawings_that_do() {
    let mut library = parse::library(fixtures::documents());
    for chart in &mut library.layouts[0].charts {
        chart.symbol = symbol("COINBASE:BTCUSD27X2026");
    }
    let selection = Selection::all(&library);
    let plan_with = |mappings: &Mappings| {
        plan(
            &library,
            &selection,
            mappings,
            &Default::default(),
            &Taken::default(),
            &Default::default(),
        )
        .layouts
        .remove(0)
    };

    let layout = plan_with(&mapped());
    assert_eq!(layout.charts.len(), 1, "one chart stands in, not each");
    assert_eq!(layout.charts[0].symbol, "BTCUSDT");
    assert!(layout.drawings > 0);
    assert!(layout.left_out.contains(&LeftOut::StandIn {
        symbol: symbol("COINBASE:BTCUSD27X2026"),
        source: DataSource::Binance,
        market: "BTCUSDT".into(),
    }));

    // With no market for any drawing either, there is nothing to open.
    let layout = plan_with(&Mappings::default());
    assert!(layout.charts.is_empty());
    assert!(layout.left_out.contains(&LeftOut::NoChart));
}

#[test]
fn a_watchlist_with_no_market_is_not_imported() {
    let plan = built(&Mappings::default());
    let list = &plan.watchlists[0];
    assert_eq!(list.markets, 0);
    assert!(
        list.left_out.contains(&LeftOut::NoMarket),
        "{:?}",
        list.left_out
    );
}

fn with_drawing(id: &str, tool: &str, on: &str, props: serde_json::Value) -> Library {
    let mut library = library();
    let source = fixtures::drawing(id, tool, on, props, &[(0, 1.0), (1, 2.0)]);
    library.layouts[0]
        .drawings
        .push(crate::model::tradingview::drawing::RawDrawing::read(id, &source).unwrap());
    library
}

fn first_layout(library: &Library, mappings: &Mappings) -> PlannedLayout {
    plan(
        library,
        &Selection::all(library),
        mappings,
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    )
    .layouts
    .remove(0)
}

#[test]
fn a_post_still_being_looked_up_is_not_called_unplaceable() {
    let library = with_drawing(
        "post",
        "LineToolTweet",
        "BINANCE:BTCUSDT",
        serde_json::json!({"position": 10.0}),
    );
    let left_out = first_layout(&library, &mapped()).left_out;
    assert!(left_out.contains(&LeftOut::PostsPlacing(1)), "{left_out:?}");
    assert!(
        !left_out.contains(&LeftOut::PostsUnplaced(1)),
        "{left_out:?}"
    );
}

#[test]
fn a_drawing_goes_to_the_chart_that_shows_the_market_it_became() {
    let library = with_drawing(
        "eth",
        "LineToolTrendLine",
        "KRAKEN:ETHUSD",
        serde_json::json!({}),
    );
    let mut mappings = mapped();
    // The second chart, BITFINEX:ETHUSD, opens on Coinbase ETH-USD; so does this symbol.
    mappings.found(
        symbol("KRAKEN:ETHUSD"),
        Match::Substitute(market(DataSource::Coinbase, "ETH-USD")),
    );
    let layout = first_layout(&library, &mappings);
    let key = InstrumentId::new(DataSource::Coinbase, "ETH-USD").key();
    assert_eq!(layout.charts[1].drawings.get(&key).len(), 1);
    assert!(
        !layout
            .left_out
            .iter()
            .any(|entry| matches!(entry, LeftOut::OtherMarket { .. })),
        "{:?}",
        layout.left_out
    );
}

#[test]
fn charts_on_one_interval_import_linked() {
    let mut library = library();
    for chart in &mut library.layouts[0].charts {
        chart.interval = "60".into();
    }
    let plan = plan(
        &library,
        &Selection::all(&library),
        &mapped(),
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    );
    let layout = &plan.layouts[0];
    assert_eq!(layout.timeframe, Timeframe::HOUR_1);
    assert!(layout.charts.iter().all(|chart| chart.timeframe.is_none()));
    assert!(layout.sync().timeframe);
}

#[test]
fn a_chart_on_an_interval_there_is_no_timeframe_for_takes_the_shared_one() {
    let mut library = library();
    library.layouts[0].charts[0].interval = "bogus".into();
    let plan = plan(
        &library,
        &Selection::all(&library),
        &mapped(),
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    );
    let layout = &plan.layouts[0];
    assert!(layout.left_out.contains(&LeftOut::Interval("bogus".into())));
    assert_eq!(layout.timeframe, Timeframe::HOUR_1);
    assert!(layout.charts.iter().all(|chart| chart.timeframe.is_none()));
}

/// A stock mapped to Alpaca, which has no seconds candles, beside a crypto chart.
fn seconds_on_a_stock(other_interval: &str, picked: Option<Timeframe>) -> Plan {
    let mut library = library();
    library.layouts[0].charts[0].interval = "30S".into();
    library.layouts[0].charts[1].interval = other_interval.into();
    let mut mappings = mapped();
    mappings.found(
        symbol("BINANCE:BTCUSDT"),
        Match::Substitute(market(DataSource::Alpaca, "AAPL")),
    );
    let mut selection = Selection::all(&library);
    if let Some(timeframe) = picked {
        let id = library.layouts[0].id.clone();
        selection.fallbacks.insert(id, timeframe);
    }
    plan(
        &library,
        &selection,
        &mappings,
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    )
}

#[test]
fn an_interval_the_mapped_market_has_no_candles_for_is_flagged_and_replaced() {
    let layout = seconds_on_a_stock("60", None).layouts.remove(0);
    assert!(layout.left_out.contains(&LeftOut::Unserved {
        source: DataSource::Alpaca,
        timeframe: Timeframe::parse("30s").unwrap(),
    }));
    assert_eq!(
        layout.fallback,
        Some(Fallback {
            timeframe: Timeframe::HOUR_1,
            choices: vec![Timeframe::HOUR_1, Timeframe::DAY_1],
        })
    );
    assert_eq!(layout.intervals(), [Timeframe::HOUR_1]);
}

#[test]
fn the_person_picks_what_a_replaced_interval_becomes() {
    let layout = seconds_on_a_stock("60", Some(Timeframe::DAY_1))
        .layouts
        .remove(0);
    assert_eq!(layout.timeframe, Timeframe::DAY_1);
    assert_eq!(layout.charts[0].timeframe, None);
    assert_eq!(layout.charts[1].timeframe, Some(Timeframe::HOUR_1));
}

/// A day is on offer because every market has it.
#[test]
fn every_market_serves_the_last_resort_interval() {
    for source in DataSource::ALL {
        assert!(source.serves(Timeframe::DAY_1), "{source:?}");
    }
    assert!(degenview_market_core::Listing::BINANCE_PERPETUAL.serves(Timeframe::DAY_1));
}

/// Two charts of one symbol on their own intervals: a drawing shown on minutes only goes to the
/// minute chart, not to the first.
#[test]
fn a_drawing_limited_to_some_intervals_goes_to_a_chart_that_shows_it() {
    let mut library = library();
    let charts = &mut library.layouts[0].charts;
    charts[0].interval = "1D".into();
    charts[1].interval = "15".into();
    charts[1].symbol = charts[0].symbol.clone();
    let line = fixtures::drawing(
        "minutes",
        "LineToolTrendLine",
        "BINANCE:BTCUSDT",
        serde_json::json!({"intervalsVisibilities": {"days": false}}),
        &[(0, 100.0), (1, 120.0)],
    );
    library.layouts[0].drawings = vec![RawDrawing::read("minutes", &line).unwrap()];
    let plan = plan(
        &library,
        &Selection::all(&library),
        &mapped(),
        &Default::default(),
        &Taken::default(),
        &ChartAppearance::default(),
    );
    let key = InstrumentId::new(DataSource::Binance, "BTCUSDT").key();
    let charts = &plan.layouts[0].charts;
    assert_eq!(charts[0].drawings.get(&key).len(), 0);
    assert_eq!(charts[1].drawings.get(&key).len(), 1);
}

/// A drawing that comes over but is not on the screen is said to be so, once: hidden in the
/// Object tree, or limited to intervals other than the one its chart opens on.
#[test]
fn drawings_that_will_not_show_are_counted() {
    let mut library = library();
    library.layouts[0].charts[0].interval = "1D".into();
    let on = library.layouts[0].charts[0].symbol.clone();
    library.layouts[0].drawings = [
        ("shown", serde_json::json!({})),
        ("hidden", serde_json::json!({"visible": false})),
        (
            "minutes",
            serde_json::json!({"intervalsVisibilities": {"days": false}}),
        ),
        (
            "both",
            serde_json::json!({"visible": false, "intervalsVisibilities": {"days": false}}),
        ),
    ]
    .into_iter()
    .map(|(id, props)| {
        let line = fixtures::drawing(
            id,
            "LineToolTrendLine",
            on.as_str(),
            props,
            &[(0, 100.0), (1, 120.0)],
        );
        RawDrawing::read(id, &line).unwrap()
    })
    .collect();

    let layout = first_layout(&library, &mapped());

    let entry = |wanted: LeftOut| layout.left_out.contains(&wanted);
    assert!(entry(LeftOut::HiddenDrawings(2)), "{:?}", layout.left_out);
    assert!(entry(LeftOut::HiddenOnInterval(1)), "{:?}", layout.left_out);
}

/// TradingView's groups as its sources responses give them: a drawing names its innermost group,
/// a group the one it is in.
#[test]
fn groups_and_names_come_over_as_they_were_in_the_object_tree() {
    use crate::model::drawings::groups::{self, Node};
    use serde_json::json;

    let drawing = |id: &str, group: Option<&str>, z: i64, title: &str| {
        let mut source = fixtures::drawing(
            id,
            "LineToolTrendLine",
            "BINANCE:BTCUSDT",
            json!({ "title": title }),
            &[(0, 1.0), (1, 2.0)],
        );
        if let Some(group) = group {
            source["groupId"] = json!(group);
        }
        source["state"]["zorder"] = json!(z);
        source
    };
    let fetched = vec![
        fixtures::layout_page("Ab", 1),
        fixtures::grouped_sources(
            "Ab",
            2,
            &[
                drawing("top", None, 50, "Loose"),
                drawing("inner", Some("sub"), 40, ""),
                // Stacked between its group's drawings, but not one of them: the group is
                // kept together where its lowest drawing is.
                drawing("between", None, 30, "Between"),
                drawing("outer", Some("lv"), 20, "High"),
                drawing("unknown", Some("zz"), 10, ""),
                drawing("moved", Some("gone"), 5, "Moved"),
            ],
            json!({
                "lv": {"id": "lv", "name": "Levels", "symbol": "BINANCE:BTCUSDT"},
                "sub": {"id": "sub", "name": "Weekly", "parentId": "lv"},
                "gone": {"id": "gone", "name": "Old"},
            }),
        ),
        // A later delta: a group deleted and its drawing taken out of it.
        fixtures::grouped_sources(
            "Ab",
            3,
            &[drawing("moved", None, 5, "Moved")],
            json!({"gone": null}),
        ),
    ];
    let library = parse::library(fetched);
    let layout = first_layout(&library, &mapped());

    fn shape(nodes: &[Node]) -> String {
        nodes
            .iter()
            .map(|node| match node {
                Node::Drawing(drawing) => {
                    let name = &drawing.filing().unwrap().name;
                    if name.is_empty() {
                        "-".to_owned()
                    } else {
                        name.clone()
                    }
                }
                Node::Group(group) => format!("{}[{}]", group.name, shape(&group.children)),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    let key = InstrumentId::new(DataSource::Binance, "BTCUSDT").key();
    let set = layout.charts[0].drawings.get(&key);
    assert_eq!(
        shape(&groups::build(set)),
        "Loose Between Levels[Weekly[-] High] - Moved",
        "the drawing naming an unknown group is in none"
    );
}

fn in_every_mode(taken: &Taken, selection: impl FnOnce(&Library) -> Selection) -> Plan {
    let library = parse::library(fixtures::documents_in_every_mode());
    plan(
        &library,
        &selection(&library),
        &mapped(),
        &Default::default(),
        taken,
        &ChartAppearance::default(),
    )
}

#[test]
fn each_drawing_stays_synced_as_it_was_in_tradingview() {
    let plan = in_every_mode(&Taken::default(), Selection::all);
    let layout = &plan.layouts[0];
    let key = InstrumentId::new(DataSource::Binance, "BTCUSDT").key();
    // The two of the fixtures and the one not synced are the chart's own.
    assert_eq!(layout.charts[0].drawings.get(&key).len(), 3);
    assert_eq!((layout.shared.len(), plan.global.drawings.len()), (1, 1));
    assert_eq!((layout.drawings, plan.drawing_count()), (4, 5));
    assert!(layout.left_out.contains(&LeftOut::SyncedInLayout(1)));
    assert_eq!(layout.drawings_on(&layout.charts[0]), 4);
    assert_eq!(layout.drawings_on(&layout.charts[1]), 0);
    for shared in layout.shared.iter().chain(&plan.global.drawings) {
        assert_eq!(shared.market, key);
        assert!(shared.drawing.stored_id() >= FIRST_ID);
    }
    // The chart's own drawings say where they stack among the shared ones.
    for own in layout.charts[0].drawings.get(&key) {
        let z = own.filing().and_then(|filing| filing.z);
        assert_eq!(z, Some(layout.shared[0].z));
    }
}

#[test]
fn a_globally_synced_drawing_is_added_once() {
    let first = in_every_mode(&Taken::default(), Selection::all);
    let id = first.global.drawings[0].drawing.stored_id();
    let again = in_every_mode(&Taken::default(), Selection::all);
    assert_eq!(again.global.drawings[0].drawing.stored_id(), id);
    assert_ne!(
        again.layouts[0].shared[0].drawing.stored_id(),
        first.layouts[0].shared[0].drawing.stored_id(),
        "the layout is a new one, with drawings of its own"
    );

    let taken = Taken {
        drawings: [id].into(),
        ..Taken::default()
    };
    let here = in_every_mode(&taken, Selection::all);
    assert!(here.global.drawings.is_empty());
    assert_eq!(here.global.left_out, [LeftOut::AlreadyHere(1)]);
}

#[test]
fn globally_synced_drawings_come_with_a_layout() {
    let none = in_every_mode(&Taken::default(), |library| Selection {
        layouts: Default::default(),
        ..Selection::all(library)
    });
    assert_eq!(none.global, PlannedGlobal::default());
}

#[test]
fn a_drawing_that_changed_mode_is_where_it_was_seen_last() {
    let line = |mode| fixtures::sharing(fixtures::trend_line("moved"), mode);
    let found = parse::library(vec![
        fixtures::sources("Ab", 1, &[line(1)]),
        fixtures::global_sources(2, &[line(2)]),
    ]);
    assert_eq!(found.global.drawings.len(), 1);
    assert!(found.layouts.is_empty(), "nothing left in the layout");

    let back = parse::library(vec![
        fixtures::global_sources(1, &[line(2)]),
        fixtures::sources("Ab", 2, &[line(1)]),
    ]);
    assert!(back.global.drawings.is_empty());
    assert_eq!(back.layouts[0].drawings[0].reach, Some(Reach::Layout));
}

fn missing(name: &str, count: usize) -> LeftOut {
    LeftOut::Indicator {
        name: name.into(),
        count,
    }
}

#[test]
fn indicators_left_out_are_named_and_said_once() {
    const TITLED: &str = "Script$USER;aaaa56789abcdef0123456789abcdef0@tv-scripting-101[v.4.0]";
    const NEWER: &str = "Script$USER;aaaa56789abcdef0123456789abcdef0@tv-scripting-101[v.5.0]";
    const UNTITLED: &str = "Script$USER;bbbb56789abcdef0123456789abcdef0@tv-scripting-101[v.1.0]";
    const OTHER: &str = "Script$USER;cccc56789abcdef0123456789abcdef0@tv-scripting-101[v.1.0]";
    const PUBLIC: &str = "Script$PUB;h2EL3ALo2d1FnVNCDruYNEJPGnQW1xGp@tv-scripting-101[v.3.0]";
    const ICHIMOKU: &str = "Script$STD;Ichimoku%1Cloud@tv-scripting-101[v.33.0]";
    let saved = serde_json::json!([
        {"scriptIdPart": "USER;aaaa56789abcdef0123456789abcdef0", "scriptName": "Session levels"},
    ]);
    let library = parse::library(vec![
        fixtures::layout_with_studies(
            "Ab",
            10,
            &[TITLED, UNTITLED, UNTITLED, PUBLIC, ICHIMOKU],
            &[UNTITLED, OTHER, NEWER, ICHIMOKU],
        ),
        parse::Fetched {
            at_ms: 20,
            folder: 0,
            document: parse::Document::SavedScripts {
                json: saved.to_string(),
            },
        },
    ]);
    assert_eq!(
        first_layout(&library, &mapped()).left_out,
        [
            missing("Session levels", 1),
            missing("Ichimoku Cloud", 1),
            LeftOut::UnnamedIndicators(StudyKind::Own, 2),
            LeftOut::UnnamedIndicators(StudyKind::Community, 1),
        ]
    );
}

#[test]
fn an_own_script_added_to_two_charts_is_said_once() {
    let mut documents = fixtures::documents();
    documents.retain(|fetched| !matches!(fetched.document, parse::Document::LayoutPage { .. }));
    let script = "Script$USER;abc@tv-scripting-101[v.12.0]";
    documents.push(fixtures::layout_with_studies(
        "Ab",
        10,
        &[script],
        &[script],
    ));
    let layout = first_layout(&parse::library(documents), &mapped());
    assert_eq!(layout.own_scripts.len(), 2, "one on each chart");
    assert_eq!(
        layout.left_out,
        [LeftOut::IndicatorSettings {
            name: "My bands".into(),
            count: 1,
        }]
    );
}

#[test]
fn two_scripts_of_one_title_are_two_indicators() {
    let saved = serde_json::json!([
        {"scriptIdPart": "USER;aaaa", "scriptName": "Levels"},
        {"scriptIdPart": "USER;bbbb", "scriptName": "Levels"},
    ]);
    let library = parse::library(vec![
        fixtures::layout_with_studies(
            "Ab",
            10,
            &["Script$USER;aaaa@tv-scripting-101[v.1.0]"],
            &[
                "Script$USER;aaaa@tv-scripting-101[v.1.0]",
                "Script$USER;bbbb@tv-scripting-101[v.1.0]",
            ],
        ),
        parse::Fetched {
            at_ms: 20,
            folder: 0,
            document: parse::Document::SavedScripts {
                json: saved.to_string(),
            },
        },
    ]);
    assert_eq!(
        first_layout(&library, &mapped()).left_out,
        [missing("Levels", 2)]
    );
}

#[test]
fn built_ins_on_a_market_without_indicators_have_their_names() {
    let mut mappings = mapped();
    mappings.found(
        symbol("BINANCE:BTCUSDT"),
        Match::Exact(market(DataSource::CoinMarketCap, "fear-and-greed")),
    );
    let ids = [
        "MF@tv-basicstudies-274",
        "KLTNR@tv-basicstudies-274",
        "MAExp@tv-basicstudies-274",
        "BB@tv-basicstudies-274",
    ];
    let library = parse::library(vec![fixtures::layout_with_studies("Ab", 10, &ids, &[])]);
    let left_out = first_layout(&library, &mappings).left_out;
    for name in [
        "Money Flow Index",
        "Keltner Channels",
        "EMA 9",
        "Bollinger Bands",
    ] {
        assert!(left_out.contains(&missing(name, 1)), "{name}: {left_out:?}");
    }
}

#[test]
fn prediction_markets_take_the_indicators_of_one_value_per_bar_and_name_the_rest_once() {
    let mut mappings = mapped();
    for (tv, source, own) in [
        ("BINANCE:BTCUSDT", DataSource::Polymarket, "bitcoin-up"),
        ("BITFINEX:ETHUSD", DataSource::Kalshi, "KXETH"),
    ] {
        mappings.found(symbol(tv), Match::Exact(market(source, own)));
    }
    let ids = [
        "Volume@tv-basicstudies-274",
        "MAExp@tv-basicstudies-274",
        "BB@tv-basicstudies-274",
        "MF@tv-basicstudies-274",
        "Script$USER;abc@tv-scripting-101[v.12.0]",
        "Script$PUB;h2EL3ALo2d1FnVNCDruYNEJPGnQW1xGp@tv-scripting-101[v.3.0]",
    ];
    let mut documents = fixtures::documents();
    documents.retain(|fetched| !matches!(fetched.document, parse::Document::LayoutPage { .. }));
    documents.push(fixtures::layout_with_studies("Ab", 10, &ids, &ids));
    let layout = first_layout(&parse::library(documents), &mappings);
    assert_eq!(layout.charts.len(), 2);
    for chart in &layout.charts {
        assert!(chart.source.is_prediction_market());
        assert!(chart.indicators.show_ema);
        assert_eq!(chart.indicators.ema_period, 9);
        assert!(chart.indicators.show_bollinger);
        assert!(!chart.indicators.show_volume);
        assert!(chart.pine_instances.is_empty());
    }
    assert!(layout.own_scripts.is_empty());
    assert_eq!(
        layout.left_out,
        [
            missing(BuiltIn::Volume.display_title(), 1),
            missing("Money Flow Index", 1),
            missing("My bands", 1),
            LeftOut::UnnamedIndicators(StudyKind::Community, 1),
        ]
    );
}

#[test]
fn charts_of_one_market_without_a_match_are_counted() {
    let mut library = parse::library(vec![fixtures::layout_with_studies("Ab", 10, &[], &[])]);
    for chart in &mut library.layouts[0].charts {
        chart.symbol = symbol("NOPE:XYZ");
    }
    assert_eq!(
        first_layout(&library, &mapped()).left_out,
        [
            LeftOut::Chart {
                symbol: symbol("NOPE:XYZ"),
                count: 2,
            },
            LeftOut::NoChart,
        ]
    );
}
