use super::*;
use crate::service::custom::tests::Scratch;
use crate::ui::settings::data_sources::{Preset, PushSheet};

#[test]
fn a_file_is_looked_at_whole_or_in_part() {
    let file = Scratch::new("time,price\n2024-03-05,1\n");
    let (connector, found) = look_at(file.path()).unwrap().unwrap();
    assert_eq!(connector.place(), file.path().to_string_lossy());
    assert_eq!(found.columns, ["time", "price"]);

    // A document longer than the sample is read whole.
    let rows: Vec<String> = (0..60_000)
        .map(|n| format!("{{\"t\":{},\"price\":1}}", 1_700_000_000 + n))
        .collect();
    file.write(&format!("[{}]", rows.join(",\n ")));
    let (_, found) = look_at(file.path()).unwrap().unwrap();
    // The keys of a JSON object come in alphabetical order.
    assert_eq!(found.columns, ["price", "t"]);

    file.write("");
    assert!(look_at(file.path()).is_err());
}

#[test]
fn a_setup_keeps_a_sources_codes_to_change_it_and_new_ones_to_copy_it() {
    let file = Scratch::new("time,price\n2024-03-05,1\n2024-03-06,2\n");
    let store = Store::open_in_memory().unwrap();
    let (connector, found) = look_at(file.path()).unwrap().unwrap();
    let first = draft(&store, connector.clone(), found.clone(), None);
    let (source, series) = first.build("one").unwrap();
    let code = series[0].code.clone();
    let _ = catalog::save(&store, source, series).unwrap();
    let (source, series) = held(&store, "one").unwrap();

    let mut from = From {
        setup: Setup::of(&source, &series),
        reuse: Reuse::Edit,
        editing: Some(source.clone()),
    };
    let changed = draft(&store, connector.clone(), found.clone(), Some(&from));
    let (next, kept) = changed.build("one").unwrap();
    assert_eq!(kept[0].code, code);
    assert_eq!(next.mapping, source.mapping);
    assert!(!changed.rereads(&source, &from.setup));

    from.reuse = Reuse::Copy;
    from.editing = None;
    let (_, copied) = draft(&store, connector, found, Some(&from))
        .build("two")
        .unwrap();
    assert_ne!(copied[0].code, code);
}

#[test]
fn a_second_source_of_the_same_place_is_numbered() {
    let file = Scratch::new("time,price\n2024-03-05,1\n");
    let store = Store::open_in_memory().unwrap();
    let (connector, found) = look_at(file.path()).unwrap().unwrap();
    let (source, series) = draft(&store, connector, found, None).build("one").unwrap();
    let name = source.name.clone();
    let _ = catalog::save(&store, source, series).unwrap();

    assert_eq!(own_name(&store, "two", &name), format!("{name} (2)"));
    assert_eq!(own_name(&store, "one", &name), name);
}

#[test]
fn a_file_that_is_no_setup_is_refused() {
    let file = Scratch::new("{\"version\": 99}");
    assert!(read_setup(file.path()).unwrap_err().contains("newer"));
    file.write("time,price\n");
    assert!(
        read_setup(file.path())
            .unwrap_err()
            .contains("not a saved setup")
    );
}

#[test]
fn a_key_stays_with_the_server_it_was_typed_for() {
    let mut form = WebForm {
        url: "https://api.test/x".to_owned(),
        auth: crate::model::custom::AuthKind::Bearer,
        ..WebForm::default()
    };
    let Ok(Asked::Api(settings)) = form.settings() else {
        panic!("the form is complete");
    };
    let source = SourceDefinition {
        id: "web-host-test".to_owned(),
        name: "api.test".to_owned(),
        enabled: true,
        connector: Connector::Rest {
            request: settings.clone(),
            format: degenview_data::decode::Format::Ndjson,
        },
        mapping: degenview_data::mapping::Mapping::new(
            "t",
            degenview_data::mapping::ValueColumns::Ticks { price: "p".into() },
        ),
        aliases: Default::default(),
    };
    let nothing = Secret::default();
    assert!(keep_secret(&source, &nothing).is_err());
    keep_secret(&source, &Secret("k3y-k3y".to_owned())).unwrap();
    // Changing the source without typing the key again keeps it.
    keep_secret(&source, &nothing).unwrap();
    let editing = Some(source.id.as_str());
    assert_eq!(
        secret_for(settings.origin(), &nothing, editing).as_deref(),
        Some("k3y-k3y")
    );

    form.url = "https://elsewhere.test/x".to_owned();
    let moved = form.settings().unwrap();
    assert_eq!(secret_for(moved.origin(), &nothing, editing), None);
    assert!(ask(moved, &nothing, editing).is_err());
}

#[test]
fn a_stream_is_listened_to_for_a_moment_to_propose_how_to_read_it() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let row = r#"{"time":1700000000,"price":5}"#;
        socket.send(tungstenite::Message::text(row)).unwrap();
        let _ = socket.close(None);
        while socket.read().is_ok() {}
    });
    let form = WebForm {
        url,
        ..WebForm::for_stream()
    };
    let (connector, found) = ask(form.settings().unwrap(), &Secret::default(), None)
        .unwrap()
        .unwrap();
    assert!(form.settings().unwrap().describes(&connector));
    assert_eq!(found.columns, ["price", "time"]);
    assert_eq!(found.mapping.unwrap().time, "time");
}

/// `cargo test --release -p degenview --lib what_a_thousand_series_cost -- --ignored --nocapture`.
#[test]
#[ignore = "prints timings for a person to read"]
fn what_a_thousand_series_cost() {
    use crate::service::custom;
    use degenview_data_core::DataKind;
    use degenview_market_core::DataSource;
    let store = Store::open_in_memory().unwrap();
    let series: Vec<SymbolDefinition> = (0..1_000)
        .map(|n| {
            let code = SymbolCode::parse(&format!("MANY_{n}")).unwrap();
            SymbolDefinition::new(code, "many", DataKind::Ticks)
        })
        .collect();
    let source = SourceDefinition {
        id: "many".to_owned(),
        name: "many".to_owned(),
        enabled: false,
        connector: Connector::Push {
            token_sha256: String::new(),
            register: true,
            delete: false,
        },
        mapping: degenview_data::mapping::Mapping::new(
            "t",
            degenview_data::mapping::ValueColumns::Ticks { price: "p".into() },
        ),
        aliases: Default::default(),
    };
    store
        .save_data_catalog(std::slice::from_ref(&source), &series)
        .unwrap();
    let started = Instant::now();
    for definition in &series {
        custom::add_for_test(definition.clone());
    }
    println!("publishing them one by one: {:?}", started.elapsed());

    let each = |what: &str, times: u32, work: &mut dyn FnMut()| {
        let started = Instant::now();
        for _ in 0..times {
            work();
        }
        println!("{what}: {:?}", started.elapsed() / times);
    };
    each("the Data Sources page reads its rows", 50, &mut || {
        assert_eq!(rows(&store)[0].series.len(), 1_000);
    });
    let venue = crate::service::for_source(DataSource::Custom);
    each("the picker lists them all", 50, &mut || {
        assert!(venue.search().known_tickers("").hits.len() >= 1_000);
    });
    each("the picker searches them", 50, &mut || {
        assert!(!venue.search().known_tickers("MANY_99").hits.is_empty());
    });
    each("a frame asks one market's facts", 100_000, &mut || {
        std::hint::black_box(DataSource::Custom.market_grid("MANY_500"));
    });
}

/// The sheet a click on "Add MetaTrader 5…" opens.
fn metatrader_sheet(store: &Store) -> PushSheet {
    match push::metatrader(store).unwrap() {
        push::MetaTrader::Sheet(sheet) => sheet,
        push::MetaTrader::InUse => panic!("a sheet was expected"),
    }
}

#[test]
fn the_metatrader_source_is_added_at_once_with_what_the_bridge_needs() {
    let store = Store::open_in_memory().unwrap();
    let sheet = metatrader_sheet(&store);
    assert_eq!(sheet.preset, Some(Preset::MetaTrader5));
    let id = sheet.created.expect("the source made");
    let token = sheet.token.expect("its token, shown once");
    assert!(token.0.starts_with("dvpush_"));

    let (source, series) = held(&store, &id).expect("kept");
    assert_eq!(source.name, "MetaTrader 5");
    assert!(source.enabled);
    assert!(series.is_empty());
    // The bridge adds and describes symbols, and never removes any.
    let Connector::Push {
        register, delete, ..
    } = source.connector
    else {
        panic!("a push source");
    };
    assert!(register && !delete);
}

#[test]
fn a_second_click_uses_the_source_nothing_has_sent_to() {
    let store = Store::open_in_memory().unwrap();
    let first = metatrader_sheet(&store);
    let second = metatrader_sheet(&store);

    // The first sheet was closed with its token unread: the same source gets a token that is
    // shown, and no second source is left beside it.
    assert_eq!(second.created, first.created);
    assert_eq!(second.preset, Some(Preset::MetaTrader5));
    assert_ne!(
        second.token.map(|token| token.0),
        first.token.map(|token| token.0)
    );
    let named = store
        .data_sources()
        .into_iter()
        .filter(|source| source.name == "MetaTrader 5")
        .count();
    assert_eq!(named, 1);
}

#[test]
fn a_source_the_bridge_sends_to_keeps_its_token_on_a_second_click() {
    let store = Store::open_in_memory().unwrap();
    let id = metatrader_sheet(&store).created.expect("the source made");
    let (source, _) = held(&store, &id).expect("kept");
    let Connector::Push {
        token_sha256: before,
        ..
    } = source.connector.clone()
    else {
        panic!("a push source");
    };
    // The bridge registered a symbol.
    let mut definition = SymbolDefinition::new(
        SymbolCode::parse("MT5_EURUSD").unwrap(),
        "EURUSD",
        degenview_data_core::DataKind::Candles,
    );
    definition.resolution = Some(degenview_market_core::Timeframe::DAY_1);
    let series = vec![definition];
    let _ = catalog::save(&store, source, series).unwrap();

    assert!(matches!(
        push::metatrader(&store).unwrap(),
        push::MetaTrader::InUse
    ));
    let (source, _) = held(&store, &id).expect("kept");
    let Connector::Push { token_sha256, .. } = source.connector else {
        panic!("a push source");
    };
    assert_eq!(
        token_sha256, before,
        "the token the bridge uses is untouched"
    );
    assert_eq!(store.data_sources().len(), 1);
}

fn terminal_survey(names: &[(&str, bool)]) -> degenview_data::metatrader::Survey {
    degenview_data::metatrader::Survey {
        symbols: names
            .iter()
            .map(
                |&(name, in_market_watch)| degenview_data::metatrader::TerminalSymbol {
                    name: name.to_owned(),
                    description: String::new(),
                    path: format!("Forex\\{name}"),
                    digits: 5,
                    tick_size: 0.00001,
                    currency: "USD".to_owned(),
                    in_market_watch,
                },
            )
            .collect(),
        clocks: vec![degenview_data::metatrader::ServerClock::UTC],
    }
}

#[test]
fn reading_the_terminal_takes_over_what_the_bridge_sent() {
    let store = Store::open_in_memory().unwrap();
    let bridge = metatrader_sheet(&store).created.expect("the source made");
    let (source, _) = held(&store, &bridge).expect("kept");
    let mut series = SymbolDefinition::new(
        SymbolCode::parse("MT5_OVER_US30").unwrap(),
        "US30",
        degenview_data_core::DataKind::Candles,
    );
    series.resolution = Some(degenview_market_core::Timeframe::MINUTE_1);
    let _ = catalog::save(&store, source, vec![series]).unwrap();

    let survey = terminal_survey(&[("OVER_EURUSD", true), ("OVER_US30", false)]);
    let mut sheet = MetaTraderSheet::default();
    metatrader::read(&store, &mut sheet, survey.clone());
    // Market Watch, and what the bridge had whether or not it is in it.
    let picked: Vec<&str> = sheet.form.picked.iter().map(String::as_str).collect();
    assert_eq!(picked, ["OVER_EURUSD", "OVER_US30"]);

    metatrader::save(&store, &sheet, &survey).unwrap();
    let sources = store.data_sources();
    assert_eq!(sources.len(), 1);
    assert!(matches!(sources[0].connector, Connector::MetaTrader { .. }));
    assert_eq!(store.data_series().len(), 2);

    // Changed: the source keeps its identity and its name.
    let id = sources[0].id.clone();
    let mut edit = metatrader::of(&store, &id).expect("its sheet");
    // A symbol the terminal no longer lists can still be unselected.
    metatrader::read(&store, &mut edit, terminal_survey(&[("OVER_EURUSD", true)]));
    let Answer::Read(listed) = &edit.answer else {
        panic!("{:?}", edit.answer);
    };
    assert!(
        listed
            .symbols
            .iter()
            .any(|symbol| symbol.name == "OVER_US30")
    );
    edit.form.picked.remove("OVER_US30");
    metatrader::save(&store, &edit, &survey).unwrap();
    assert_eq!(store.data_sources()[0].id, id);
    assert_eq!(store.data_series().len(), 1);
}

fn dxfeed_form(symbols: &str) -> DxFeedForm {
    DxFeedForm {
        symbols: symbols.to_owned(),
        ..DxFeedForm::default()
    }
}

#[test]
fn the_dxfeed_demo_is_added_as_a_stream_with_a_series_for_each_symbol() {
    let store = Store::open_in_memory().unwrap();
    save_dxfeed(&store, &dxfeed_form("spy aapl")).unwrap();

    let sources = store.data_sources();
    assert_eq!(sources.len(), 1);
    let (source, series) = held(&store, &sources[0].id).expect("kept");
    assert_eq!(source.name, "dxFeed");
    assert!(source.enabled);
    assert!(matches!(source.connector, Connector::Stream { .. }));
    let codes: Vec<_> = series.iter().map(|s| s.code.to_string()).collect();
    assert_eq!(codes, ["DX_SPY", "DX_AAPL"]);
    assert!(series.iter().all(|s| s.source == source.id));
}

#[test]
fn a_second_dxfeed_source_is_numbered_and_cannot_take_a_series_that_exists() {
    let store = Store::open_in_memory().unwrap();
    save_dxfeed(&store, &dxfeed_form("SPY")).unwrap();
    let again = save_dxfeed(&store, &dxfeed_form("SPY QQQ")).unwrap_err();
    assert!(again.contains("DX_SPY"), "{again}");
    // Nothing of the refused one is left.
    assert_eq!(store.data_sources().len(), 1);

    save_dxfeed(&store, &dxfeed_form("QQQ")).unwrap();
    let mut names: Vec<_> = store.data_sources().into_iter().map(|s| s.name).collect();
    names.sort();
    assert_eq!(names, ["dxFeed", "dxFeed (2)"]);

    // A form that cannot be built says why and adds nothing.
    let nothing = save_dxfeed(&store, &dxfeed_form(" ")).unwrap_err();
    assert!(nothing.contains("symbol"), "{nothing}");
    assert_eq!(store.data_sources().len(), 2);
}

#[test]
fn saving_a_source_leaves_the_series_other_tests_made() {
    use crate::service::custom::{add_for_test, library};
    let code = SymbolCode::parse("SHARED_BY_TESTS").unwrap();
    add_for_test(SymbolDefinition::new(
        code.clone(),
        "elsewhere",
        degenview_data_core::DataKind::Ticks,
    ));
    let store = Store::open_in_memory().unwrap();
    save_dxfeed(&store, &dxfeed_form("SPY")).unwrap();
    let _ = push::metatrader(&store).unwrap();
    assert!(
        library().definitions().iter().any(|held| held.code == code),
        "the series list is one for every test of the process"
    );
}
