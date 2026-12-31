//! The whole import: a folder read, symbols matched, previewed and written into real stores.

use super::*;
use crate::model::drawings::synced::Scope;
use crate::model::tradingview::fixtures;
use crate::model::tradingview::parse::{self, Document};
use crate::model::tradingview::plan::{LeftOut, Unmatched};
use crate::service::tradingview::cache::testing::{self, Fake, Scratch};
use crate::service::work_queue::{JOB_DEADLINE, wait_until};
use crate::store::scripts::ScriptStore;
use crate::store::watchlist::WatchlistStore;
use crate::store::{SharedStore, Store};
use degenview_market::venue::search::SearchResult;
use std::sync::Mutex;

/// A data folder holding the fixtures' documents.
fn data_folder(scratch: &Scratch) -> PathBuf {
    folder_of(scratch, fixtures::documents())
}

fn folder_of(scratch: &Scratch, documents: Vec<parse::Fetched>) -> PathBuf {
    let folder = scratch.path().join("TradingView");
    let entries: Vec<(String, String)> = documents
        .into_iter()
        .enumerate()
        .map(|(index, fetched)| match fetched.document {
            Document::LayoutPage { html } => {
                ("https://www.tradingview.com/chart/".to_owned(), html)
            }
            Document::Sources { layout, json, .. } => (
                format!(
                    "https://charts-storage.tradingview.com/charts-storage/get/layout/{layout}\
                     /sources?n={index}"
                ),
                json,
            ),
            Document::GlobalSources { json, .. } => (
                format!(
                    "https://charts-storage.tradingview.com/charts-storage/get/user/sources\
                     ?n={index}"
                ),
                json,
            ),
            Document::Watchlists { json, .. } => (
                "https://www.tradingview.com/api/v1/symbols_list/all/".to_owned(),
                json,
            ),
            Document::Script { json, .. } => (
                format!("https://pine-facade.tradingview.com/pine-facade/get/USER%3Babc/{index}"),
                json,
            ),
            Document::SavedScripts { json } => (
                "https://pine-facade.tradingview.com/pine-facade/list/?filter=saved".to_owned(),
                json,
            ),
        })
        .collect();
    let fakes: Vec<Fake> = entries
        .iter()
        .map(|(url, body)| Fake::gzipped(url, body))
        .collect();
    testing::simple(&folder.join("Cache/Cache_Data"), &fakes);
    folder
}

/// The providers as they answer without an Alpaca key: Yahoo Finance lists the stocks.
fn search() -> Arc<Search> {
    Arc::new(|source, query| {
        use degenview_market_core::DataSource;
        let listed: &[&str] = match source {
            DataSource::Alpaca => {
                return Err(ProviderError::new(
                    source,
                    degenview_market::error::ErrorKind::MissingKey,
                ));
            }
            DataSource::Yahoo => &["AAPL"],
            DataSource::Binance => &["BTCUSDT"],
            DataSource::Okx => &["ETH-USDT"],
            DataSource::Coinbase => &["ETH-USD"],
            _ => &[],
        };
        Ok(listed
            .iter()
            .filter(|name| **name == query)
            .map(|name| SearchResult::new(source, *name, *name))
            .collect())
    })
}

/// A day of candles whose bar at the post's time runs from 90 to 110, in a range of 80 to 180.
fn candles() -> Arc<Candles> {
    Arc::new(|spot| {
        let bar = |offset: i64, low: f64, high: f64| degenview_market_core::Kline {
            open_time: spot.time_ms + offset * spot.timeframe.nominal_ms(),
            close_time: spot.time_ms + (offset + 1) * spot.timeframe.nominal_ms() - 1,
            open: low,
            high,
            low,
            close: high,
            volume: 1.0,
        };
        Some(vec![
            bar(-1, 80.0, 100.0),
            bar(0, 90.0, 110.0),
            bar(1, 120.0, 180.0),
        ])
    })
}

fn targets(scratch: &Scratch) -> Targets {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("open")));
    let watchlist = Arc::new(Mutex::new(WatchlistStore::new(store.clone())));
    let scripts = scratch.path().join("Scripts");
    let meta = scratch.path().join("ScriptMetadata");
    Targets {
        store,
        watchlist,
        scripts: Arc::new(move || Some(ScriptStore::new(scripts.clone(), meta.clone()))),
    }
}

fn open(targets: &Targets, folder: PathBuf, ctx: &egui::Context) -> TradingViewImport {
    let providers = Providers {
        search: search(),
        candles: candles(),
    };
    TradingViewImport::with_providers(targets.clone(), providers, Some(folder), Start::Choose, ctx)
}

/// Polls until `done`, as frames would.
fn settle(import: &mut TradingViewImport, ctx: &egui::Context, done: impl Fn(&Stage) -> bool) {
    wait_until("the import never got there", || {
        let there = done(&import.stage);
        if !there {
            import.poll(ctx);
        }
        there
    });
}

fn matched(stage: &Stage) -> bool {
    let Stage::Review(review) = stage else {
        return false;
    };
    review
        .selection
        .symbols(&review.library)
        .iter()
        .all(|(symbol, _)| review.mappings.has_answer(symbol))
}

fn planned(stage: &Stage) -> bool {
    matches!(stage, Stage::Review(review) if review.plan.is_some())
}

fn written(stage: &Stage) -> bool {
    matches!(stage, Stage::Done(_))
}

/// Asks for the preview and waits for it.
fn preview(import: &mut TradingViewImport, ctx: &egui::Context) {
    import.act(Action::Preview, ctx);
    settle(import, ctx, planned);
}

/// Imports what the preview shows and waits for it to be written.
fn write(import: &mut TradingViewImport, ctx: &egui::Context) {
    import.act(Action::Import, ctx);
    settle(import, ctx, written);
}

fn review(import: &TradingViewImport) -> &Review {
    match &import.stage {
        Stage::Review(review) => review,
        _ => panic!("not reviewing"),
    }
}

#[test]
fn a_folder_is_read_matched_previewed_and_imported() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);

    preview(&mut import, &ctx);
    let plan = review(&import).plan.as_ref().expect("a plan");
    assert_eq!(plan.layouts[0].charts.len(), 2);
    assert_eq!(plan.drawing_count(), 2, "the later delta deleted the third");

    write(&mut import, &ctx);
    let Stage::Done(summary) = &import.stage else {
        panic!("done");
    };
    assert!(summary.failures.is_empty(), "{:?}", summary.failures);
    assert_eq!(summary.layouts.len(), 1);
    assert_eq!((summary.watchlists.len(), summary.scripts.len()), (1, 1));
    assert!(import.take_added_scripts());
    assert!(!import.take_added_scripts(), "told once");

    let views = targets.store.lock().unwrap().saved_views();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].name, "Majors");
    let lists = targets.watchlist.lock().unwrap().lists().to_vec();
    assert!(lists.iter().any(|list| list.name == "Coins"));
    let mut library = (targets.scripts)().unwrap();
    assert_eq!(library.all_scripts().unwrap()[0].name, "My bands");
}

/// From a cache folder as TradingView leaves it to the layout that is saved.
#[test]
fn groups_and_drawing_names_arrive_in_the_saved_layout() {
    use crate::model::drawings::groups::{self, Node};
    use serde_json::json;

    let line = |id: &str, group: Option<&str>, z: i64, title: &str| {
        let mut source = fixtures::drawing(
            id,
            "LineToolTrendLine",
            "BINANCE:BTCUSDT",
            json!({ "title": title }),
            &[(0, 100.0), (1, 120.0)],
        );
        if let Some(group) = group {
            source["groupId"] = json!(group);
        }
        source["state"]["zorder"] = json!(z);
        source
    };
    let documents = vec![
        fixtures::layout_page("Ab", 1),
        fixtures::grouped_sources(
            "Ab",
            2,
            &[
                line("a", Some("wk"), 30, "Entry"),
                line("b", Some("lv"), 20, ""),
                line("c", Some("gone"), 10, "Loose"),
            ],
            json!({
                "lv": {"id": "lv", "name": "Levels", "symbol": "BINANCE:BTCUSDT"},
                "wk": {"id": "wk", "name": "Weekly", "parentId": "lv"},
            }),
        ),
    ];
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let mut import = open(&targets, folder_of(&scratch, documents), &ctx);
    settle(&mut import, &ctx, matched);
    preview(&mut import, &ctx);
    write(&mut import, &ctx);

    fn shape(nodes: &[Node]) -> String {
        nodes
            .iter()
            .map(|node| match node {
                Node::Drawing(drawing) => match drawing.filing().unwrap().name.as_str() {
                    "" => "-".to_owned(),
                    name => name.to_owned(),
                },
                Node::Group(group) => format!("{}[{}]", group.name, shape(&group.children)),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    let views = targets.store.lock().unwrap().saved_views();
    let chart = &views[0].charts[0];
    let key = degenview_market_core::InstrumentId::new(chart.source, &chart.symbol).key();
    assert_eq!(
        shape(&groups::build(chart.drawings.get(&key))),
        "Levels[Weekly[Entry] -] Loose"
    );
}

#[test]
fn synced_drawings_are_written_for_the_new_layout_and_a_global_one_only_once() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let folder = folder_of(&scratch, fixtures::documents_in_every_mode());
    for _ in 0..2 {
        let mut import = open(&targets, folder.clone(), &ctx);
        settle(&mut import, &ctx, matched);
        preview(&mut import, &ctx);
        write(&mut import, &ctx);
    }
    let store = targets.store.lock().unwrap();
    let views = store.saved_views();
    let rows = store.synced_drawings().unwrap();
    assert_eq!(rows.len(), 3);
    for view in &views {
        let own = rows
            .iter()
            .filter(|row| row.scope == Scope::Layout(view.id));
        assert_eq!(own.count(), 1, "{}", view.name);
    }
    assert_eq!(
        rows.iter().filter(|row| row.scope == Scope::Global).count(),
        1
    );
}

#[test]
fn importing_again_adds_beside_what_is_there() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let folder = data_folder(&scratch);
    for _ in 0..2 {
        let mut import = open(&targets, folder.clone(), &ctx);
        settle(&mut import, &ctx, matched);
        preview(&mut import, &ctx);
        write(&mut import, &ctx);
    }
    let names: Vec<String> = targets
        .store
        .lock()
        .unwrap()
        .saved_views()
        .into_iter()
        .map(|view| view.name)
        .collect();
    assert_eq!(names, ["Majors", "Majors 2"]);
}

#[test]
fn an_import_opened_by_hand_starts_on_the_welcome() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let providers = Providers {
        search: search(),
        candles: candles(),
    };
    let mut import = TradingViewImport::with_providers(
        targets,
        providers,
        Some(data_folder(&scratch)),
        Start::Welcome,
        &ctx,
    );
    assert!(matches!(import.view(), View::Welcome(None)));
    settle(&mut import, &ctx, matched);
    let View::Welcome(Some(found)) = import.view() else {
        panic!("not on the welcome");
    };
    assert!(!found.layouts.is_empty() && !found.scripts.is_empty());

    import.act(Action::Begin, &ctx);
    assert!(matches!(import.view(), View::Content(content) if content.step == Step::Choose));
    // Reading again is not opening again.
    import.act(Action::Reload, &ctx);
    assert!(matches!(import.view(), View::Working(Work::Reading)));
    settle(&mut import, &ctx, matched);
    assert!(matches!(import.view(), View::Content(_)));
}

#[test]
fn an_import_opened_on_choosing_reads_the_data_itself_and_shows_the_wait() {
    // The Setup Assistant's step reads nothing, so the import it opens has nothing handed over: it
    // reads when it opens, behind the waiting page, and goes on to choosing.
    let scratch = Scratch::new();
    let ctx = egui::Context::default();
    let mut import = open(&targets(&scratch), data_folder(&scratch), &ctx);
    assert!(matches!(import.view(), View::Working(Work::Reading)));
    settle(&mut import, &ctx, matched);
    assert!(matches!(import.view(), View::Content(content) if content.step == Step::Choose));
}

#[test]
fn a_welcome_with_nothing_to_bring_says_why() {
    let scratch = Scratch::new();
    let ctx = egui::Context::default();
    let providers = Providers {
        search: search(),
        candles: candles(),
    };
    let mut import = TradingViewImport::with_providers(
        targets(&scratch),
        providers,
        Some(scratch.path().to_owned()),
        Start::Welcome,
        &ctx,
    );
    settle(&mut import, &ctx, |stage| {
        matches!(stage, Stage::Failed { .. })
    });
    assert!(matches!(import.view(), View::Failed(..)));
}

#[test]
fn a_kind_is_taken_or_left_as_a_whole() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    let all = review(&import).selection.clone();
    assert!(!all.layouts.is_empty() && !all.scripts.is_empty());

    import.act(Action::SelectAll(Group::Layouts, false), &ctx);
    assert!(review(&import).selection.layouts.is_empty());
    assert_eq!(
        review(&import).selection.scripts,
        all.scripts,
        "one kind only"
    );
    import.act(Action::SelectAll(Group::Layouts, true), &ctx);
    assert_eq!(review(&import).selection, all);
}

#[test]
fn choices_stand_until_reset_and_closing_writes_nothing() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    let btc = TvSymbol::read("BINANCE:BTCUSDT").unwrap();
    import.act(Action::Skip(btc.clone()), &ctx);
    import.act(Action::ToggleScript("USER;abc".into()), &ctx);
    assert_eq!(*review(&import).mappings.status(&btc), Match::Skipped);
    assert!(review(&import).selection.scripts.is_empty());
    import.act(Action::Reset(btc.clone()), &ctx);
    assert!(review(&import).mappings.market(&btc).is_some());
    assert_eq!(import.act(Action::Close, &ctx), Outcome::Closed);
    assert!(targets.store.lock().unwrap().saved_views().is_empty());
}

#[test]
fn a_folder_with_nothing_in_it_says_so() {
    let scratch = Scratch::new();
    let ctx = egui::Context::default();
    let mut import = open(&targets(&scratch), scratch.path().to_owned(), &ctx);
    settle(&mut import, &ctx, |stage| {
        matches!(stage, Stage::Failed { .. })
    });
}

#[test]
fn reading_again_keeps_the_choices_made() {
    let scratch = Scratch::new();
    let ctx = egui::Context::default();
    let mut import = open(&targets(&scratch), data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    let btc = TvSymbol::read("BINANCE:BTCUSDT").unwrap();
    import.act(Action::Skip(btc.clone()), &ctx);
    import.act(Action::ToggleScript("USER;abc".into()), &ctx);

    import.act(Action::Reload, &ctx);
    assert!(matches!(import.stage, Stage::Reading(_)));
    settle(&mut import, &ctx, matched);
    assert_eq!(*review(&import).mappings.status(&btc), Match::Skipped);
    assert!(review(&import).selection.scripts.is_empty());
    // The same folder again, not the app's default.
    assert!(review(&import).folder.ends_with("TradingView"));
}

#[test]
fn a_name_taken_after_the_preview_is_still_not_taken_over() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let folder = data_folder(&scratch);
    let mut first = open(&targets, folder.clone(), &ctx);
    let mut second = open(&targets, folder, &ctx);
    for import in [&mut first, &mut second] {
        settle(import, &ctx, matched);
        preview(import, &ctx);
    }
    write(&mut first, &ctx);
    write(&mut second, &ctx);
    let names: Vec<String> = targets
        .store
        .lock()
        .unwrap()
        .saved_views()
        .into_iter()
        .map(|view| view.name)
        .collect();
    assert_eq!(names, ["Majors", "Majors 2"]);
    assert!(first.take_wrote() && !first.take_wrote());
}

/// An import is only as good as what another computer accepts from iCloud, which refuses names,
/// texts and collections past its limits.
#[test]
fn everything_imported_is_accepted_by_sync() {
    use crate::model::tradingview::drawing::RawDrawing;
    use crate::model::tradingview::library::WatchRow;
    use crate::model::tradingview::plan::{self, Mappings, Market, Selection, Taken};
    use crate::sync::record::validate::{Verdict, validate};
    use crate::sync::record::{RecordName, SCHEMA_VERSION, SyncRecord, project};

    let long = "é".repeat(2_000);
    let huge = "x".repeat(30_000);
    let mut library = parse::library(fixtures::documents_in_every_mode());
    let layout = &mut library.layouts[0];
    layout.name = Some(long.clone());
    let many: Vec<(i64, f64)> = (0..5_000).map(|i| (i, 100.0)).collect();
    let cells = vec![vec![huge.clone(); 40]; 80];
    for (id, tool, props, points) in [
        (
            "text",
            "LineToolText",
            serde_json::json!({"text": huge}),
            &many[..1],
        ),
        (
            "note",
            "LineToolTextNote",
            serde_json::json!({"text": huge}),
            &many[..2],
        ),
        (
            "table",
            "LineToolTable",
            serde_json::json!({"cells": cells}),
            &many[..1],
        ),
        ("brush", "LineToolBrush", serde_json::json!({}), &many[..]),
    ] {
        let source = fixtures::drawing(id, tool, "BINANCE:BTCUSDT", props, points);
        layout
            .drawings
            .push(RawDrawing::read(id, &source).expect(id));
    }
    library.watchlists[0].name = long.clone();
    library.watchlists[0]
        .rows
        .insert(0, WatchRow::Section(long.clone()));
    library.scripts[0].name = format!("a/b:c\\{long}");

    let selection = Selection::all(&library);
    let mut mappings = Mappings::default();
    for (symbol, _) in selection.symbols(&library) {
        let market = Market {
            source: degenview_market_core::DataSource::Binance,
            symbol: symbol.to_string(),
            name: long.clone(),
            image_url: None,
        };
        mappings.found(symbol.clone(), Match::Exact(market));
    }
    let plan = plan::plan(
        &library,
        &selection,
        &mappings,
        &Default::default(),
        &Taken::default(),
        &Default::default(),
    );
    assert_eq!(plan.drawing_count(), 9, "{:?}", plan.layouts[0].left_out);

    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let summary = apply::apply(&plan, &targets);
    assert!(summary.failures.is_empty(), "{:?}", summary.failures);

    let mut projected = Vec::new();
    for view in targets.store.lock().unwrap().saved_views() {
        let payload = serde_json::to_string(&view).unwrap();
        projected.extend(project::project_row(
            "saved_view",
            &view.id.to_string(),
            &payload,
        ));
    }
    let rows = targets.store.lock().unwrap().synced_drawings().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let payload = serde_json::to_string(&row).unwrap();
        projected.extend(project::project_row(
            "synced_drawing",
            &row.id.to_string(),
            &payload,
        ));
    }
    for list in targets.watchlist.lock().unwrap().lists() {
        let payload = serde_json::to_string(list).unwrap();
        projected.extend(project::project_row(
            "watchlist",
            &list.id.to_string(),
            &payload,
        ));
    }
    assert!(projected.len() > 6);
    for entity in projected {
        let verdict = validate(&SyncRecord {
            name: RecordName::new(entity.kind, entity.sync_id.clone()).expect(&entity.sync_id),
            schema_version: SCHEMA_VERSION,
            revision: 1,
            origin_device: "d".into(),
            modified_ms: 0,
            server_modified_ms: None,
            payload: entity.payload,
        });
        assert!(
            matches!(verdict, Verdict::Accept(_)),
            "{:?} {verdict:?}",
            entity.kind
        );
    }
    let mut scripts = (targets.scripts)().unwrap();
    let script = scripts.all_scripts().unwrap().remove(0);
    assert!(script.name.chars().count() <= 200 && !script.name.contains(['/', ':', '\\']));
}

/// The fixtures with a post beside the 90–110 bar.
fn with_a_post() -> Vec<parse::Fetched> {
    let mut post = fixtures::drawing(
        "post",
        "LineToolTweet",
        "BINANCE:BTCUSDT",
        serde_json::json!({"position": 50.0}),
        &[(0, 7.0)],
    );
    post["state"]["tweetData"] =
        serde_json::json!({"tweetUrl": "https://x.com/someone/status/1234567890123456789"});
    let mut documents = fixtures::documents();
    documents.push(fixtures::sources("Ab", 70, &[post]));
    documents
}

fn placed(stage: &Stage) -> bool {
    matched(stage)
        && matches!(stage, Stage::Review(review)
            if review.selection.spots(&review.library, &review.mappings)
                .iter()
                .all(|spot| review.placements.contains_key(spot)))
}

fn post_price(import: &TradingViewImport) -> Option<f64> {
    use crate::model::drawings::Geometry;
    let plan = review(import).plan.as_ref()?;
    plan.layouts[0].charts.iter().find_map(|chart| {
        let key = degenview_market_core::InstrumentId::new(chart.source, &chart.symbol).key();
        chart
            .drawings
            .get(&key)
            .iter()
            .find_map(|drawing| match drawing {
                crate::model::Drawing::Shape {
                    geometry: Geometry::Card { anchor, .. },
                    ..
                } => Some(anchor.price),
                _ => None,
            })
    })
}

#[test]
fn a_post_is_put_beside_its_bar_from_the_markets_candles() {
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let mut import = open(&targets, folder_of(&scratch, with_a_post()), &ctx);
    settle(&mut import, &ctx, placed);
    preview(&mut import, &ctx);
    // Half way from the high, 110, to the top of the room, 190.
    assert_eq!(post_price(&import), Some(150.0));
    let left_out = &review(&import).plan.as_ref().unwrap().layouts[0].left_out;
    assert!(
        left_out.contains(&LeftOut::PostsEstimated(1)),
        "{left_out:?}"
    );
}

#[test]
fn a_post_without_candles_is_left_out_and_can_be_tried_again() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let scratch = Scratch::new();
    let targets = targets(&scratch);
    let ctx = egui::Context::default();
    let online = Arc::new(AtomicBool::new(false));
    let (flag, working) = (Arc::clone(&online), candles());
    let providers = Providers {
        search: search(),
        candles: Arc::new(move |spot| flag.load(Ordering::SeqCst).then(|| working(spot)).flatten()),
    };
    let folder = folder_of(&scratch, with_a_post());
    let mut import =
        TradingViewImport::with_providers(targets, providers, Some(folder), Start::Choose, &ctx);
    settle(&mut import, &ctx, placed);
    preview(&mut import, &ctx);
    assert_eq!(post_price(&import), None);
    let left_out = &review(&import).plan.as_ref().unwrap().layouts[0].left_out;
    assert!(
        left_out.contains(&LeftOut::PostsUnplaced(1)),
        "{left_out:?}"
    );

    online.store(true, Ordering::SeqCst);
    import.act(Action::Back, &ctx);
    import.act(Action::Retry, &ctx);
    settle(&mut import, &ctx, placed);
    preview(&mut import, &ctx);
    assert_eq!(post_price(&import), Some(150.0));
}

/// The preview is rebuilt as each price arrives; the names in use are read once for it.
#[test]
fn rebuilding_the_preview_does_not_read_the_script_library_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let scratch = Scratch::new();
    let mut targets = targets(&scratch);
    let opened = Arc::new(AtomicUsize::new(0));
    let (counter, library) = (Arc::clone(&opened), Arc::clone(&targets.scripts));
    targets.scripts = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        library()
    });
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    preview(&mut import, &ctx);
    let once = opened.load(Ordering::SeqCst);
    assert_eq!(once, 1);
    for _ in 0..3 {
        import.act(Action::ToggleLayout("Ab".into()), &ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            import.show(ui.ctx());
        });
        output.textures_delta.clear();
        assert!(review(&import).plan.is_some(), "rebuilt");
    }
    assert_eq!(opened.load(Ordering::SeqCst), once);
}

/// A script library that answers each time it is allowed to, so a test holds the job that is
/// reading or writing it.
fn gated(targets: &mut Targets) -> std::sync::mpsc::Sender<()> {
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (released, library) = (Mutex::new(released), Arc::clone(&targets.scripts));
    targets.scripts = Arc::new(move || {
        let _ = released.lock().unwrap().recv_timeout(JOB_DEADLINE);
        library()
    });
    release
}

/// A script library whose `fatal`th opening kills the job that asked.
fn failing_at(targets: &mut Targets, fatal: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let opened = AtomicUsize::new(0);
    let library = Arc::clone(&targets.scripts);
    targets.scripts = Arc::new(move || {
        assert_ne!(
            opened.fetch_add(1, Ordering::SeqCst) + 1,
            fatal,
            "the script library broke"
        );
        library()
    });
}

#[test]
fn the_preview_and_the_import_are_worked_on_off_the_frame() {
    let scratch = Scratch::new();
    let mut targets = targets(&scratch);
    let release = gated(&mut targets);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);

    import.act(Action::Preview, &ctx);
    assert!(matches!(import.view(), View::Working(Work::Preparing)));
    release.send(()).unwrap();
    settle(&mut import, &ctx, planned);

    import.act(Action::Import, &ctx);
    assert!(matches!(import.view(), View::Working(Work::Importing)));
    // A second click starts nothing.
    import.act(Action::Import, &ctx);
    assert!(!import.take_wrote(), "nothing is written yet");
    // The names read again, then the library the scripts go into.
    release.send(()).unwrap();
    release.send(()).unwrap();
    settle(&mut import, &ctx, written);
    assert!(import.take_wrote());
    assert_eq!(targets.store.lock().unwrap().saved_views().len(), 1);
}

#[test]
fn an_import_that_dies_says_that_some_of_it_may_be_there() {
    let scratch = Scratch::new();
    let mut targets = targets(&scratch);
    // The preview's reading and the import's, then the library the scripts go into.
    failing_at(&mut targets, 3);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    preview(&mut import, &ctx);
    write(&mut import, &ctx);
    let Stage::Done(summary) = &import.stage else {
        panic!("done");
    };
    assert_eq!(summary.failures.len(), 1, "{:?}", summary.failures);
    // What was written before it died is not known, so everything looks again.
    assert!(import.take_wrote() && import.take_added_scripts());
}

#[test]
fn a_preview_that_cannot_be_prepared_goes_back_to_choosing() {
    let scratch = Scratch::new();
    let mut targets = targets(&scratch);
    failing_at(&mut targets, 1);
    let ctx = egui::Context::default();
    let mut import = open(&targets, data_folder(&scratch), &ctx);
    settle(&mut import, &ctx, matched);
    import.act(Action::Preview, &ctx);
    settle(
        &mut import,
        &ctx,
        |stage| matches!(stage, Stage::Review(review) if review.step == Step::Choose),
    );
    preview(&mut import, &ctx);
}

fn tv(symbol: &str) -> TvSymbol {
    TvSymbol::read(symbol).unwrap()
}

#[test]
fn only_what_is_still_chosen_is_searched_for_a_few_at_a_time() {
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (log, released) = (Arc::clone(&asked), Mutex::new(released));
    let mut matching = Matching::new(Arc::new(move |_, query| {
        log.lock().unwrap().push(query.to_owned());
        let _ = released.lock().unwrap().recv_timeout(JOB_DEADLINE);
        Ok(Vec::new())
    }));
    let ctx = egui::Context::default();
    let mut mappings = Mappings::default();
    let all: Vec<TvSymbol> = (0..10).map(|n| tv(&format!("BINANCE:Q{n}USDT"))).collect();
    matching.poll(&all, &mut mappings, &ctx);
    for (index, symbol) in all.iter().enumerate() {
        assert_eq!(
            matching.requests.contains(symbol),
            index < SEARCHES_AT_ONCE,
            "{symbol:?}"
        );
    }

    // Everything but the first is taken out of the selection while those are under way.
    // The gate is opened for good: a symbol takes more than one search to give up on.
    drop(release);
    wait_until("the search never ended", || {
        let answered = mappings.has_answer(&all[0]);
        if !answered {
            matching.poll(&all[..1], &mut mappings, &ctx);
        }
        answered
    });
    let asked = asked.lock().unwrap();
    assert!(
        (SEARCHES_AT_ONCE..all.len())
            .all(|n| !asked.iter().any(|name| name.starts_with(&format!("Q{n}")))),
        "{asked:?}"
    );
}

#[test]
fn a_search_that_dies_leaves_the_symbol_unmatched_not_waiting() {
    let mut matching = Matching::new(Arc::new(|_, _| panic!("the provider broke")));
    let ctx = egui::Context::default();
    let mut mappings = Mappings::default();
    let wanted = [tv("BINANCE:BTCUSDT")];
    wait_until("left waiting", || {
        let answered = mappings.has_answer(&wanted[0]);
        if !answered {
            matching.poll(&wanted, &mut mappings, &ctx);
        }
        answered
    });
    assert_eq!(
        mappings.status(&wanted[0]),
        &Match::Unmatched(Unmatched::Unreachable)
    );
}

#[test]
fn a_stock_without_an_alpaca_key_is_matched_on_yahoo() {
    let mut matching = Matching::new(search());
    let ctx = egui::Context::default();
    let mut mappings = Mappings::default();
    let wanted = [tv("NASDAQ:AAPL")];
    wait_until("never matched", || {
        let answered = mappings.has_answer(&wanted[0]);
        if !answered {
            matching.poll(&wanted, &mut mappings, &ctx);
        }
        answered
    });
    let Match::OtherProvider { market, needs_key } = mappings.status(&wanted[0]) else {
        panic!("{:?}", mappings.status(&wanted[0]));
    };
    assert_eq!(
        (market.source, market.symbol.as_str()),
        (degenview_market_core::DataSource::Yahoo, "AAPL")
    );
    assert!(needs_key);
}

/// The import's own matching, through the app's providers, for a layout's worth of US stocks:
/// without an Alpaca key every one is found on Yahoo Finance, share classes included, and four
/// searches at a time are not refused.
#[test]
#[ignore = "needs the network"]
fn live_us_stocks_without_an_alpaca_key_match_on_yahoo() {
    const TICKERS: [&str; 40] = [
        "NASDAQ:AAPL",
        "NASDAQ:MSFT",
        "NASDAQ:NVDA",
        "NASDAQ:AMZN",
        "NASDAQ:META",
        "NASDAQ:GOOGL",
        "NASDAQ:GOOG",
        "NASDAQ:TSLA",
        "NASDAQ:AVGO",
        "NASDAQ:AMD",
        "NASDAQ:NFLX",
        "NASDAQ:COST",
        "NASDAQ:ADBE",
        "NASDAQ:INTC",
        "NASDAQ:QQQ",
        "NASDAQ:COIN",
        "NASDAQ:MSTR",
        "NASDAQ:PLTR",
        "NASDAQ:HOOD",
        "NASDAQ:MARA",
        "NYSE:BRK.B",
        "NYSE:BF.B",
        "NYSE:JPM",
        "NYSE:V",
        "NYSE:MA",
        "NYSE:WMT",
        "NYSE:XOM",
        "NYSE:KO",
        "NYSE:DIS",
        "NYSE:BA",
        "NYSE:GS",
        "NYSE:UNH",
        "NYSE:ORCL",
        "NYSE:CRM",
        "NYSE:UBER",
        "AMEX:SPY",
        "AMEX:GLD",
        "AMEX:IWM",
        "AMEX:XLF",
        "AMEX:DIA",
    ];
    let mut matching = Matching::new(Arc::new(crate::service::search));
    let ctx = egui::Context::default();
    let mut mappings = Mappings::default();
    let wanted: Vec<TvSymbol> = TICKERS.iter().map(|text| tv(text)).collect();
    let started = std::time::Instant::now();
    while !wanted.iter().all(|symbol| mappings.has_answer(symbol)) {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(120),
            "still searching"
        );
        matching.poll(&wanted, &mut mappings, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    println!("{} stocks in {:?}", wanted.len(), started.elapsed());
    let unmatched: Vec<_> = wanted
        .iter()
        .filter(|symbol| {
            !matches!(
                mappings.status(symbol),
                Match::OtherProvider { .. } | Match::Exact(_)
            )
        })
        .map(|symbol| (symbol.as_str(), mappings.status(symbol).clone()))
        .collect();
    assert!(unmatched.is_empty(), "{unmatched:#?}");
    for (text, name) in [("NYSE:BRK.B", "BRK-B"), ("NYSE:BF.B", "BF-B")] {
        let market = mappings.market(&tv(text)).expect(text);
        if market.source == degenview_market_core::DataSource::Yahoo {
            assert_eq!(market.symbol, name);
        }
    }
}
