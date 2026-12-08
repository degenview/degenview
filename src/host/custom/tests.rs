use super::*;
use crate::service::custom::tests::Scratch;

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
