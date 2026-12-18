use super::*;
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, RestSettings};
use degenview_data::source::Connector;
use degenview_data::stream::StreamSettings;
use degenview_data_core::DataKind;

fn source(id: &str) -> SourceDefinition {
    SourceDefinition {
        id: id.to_owned(),
        name: id.to_owned(),
        enabled: true,
        connector: Connector::File {
            path: "ledger.csv".to_owned(),
            format: Format::Ndjson,
            watch: false,
        },
        mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
        aliases: Default::default(),
    }
}

fn series(code: &str) -> SymbolDefinition {
    SymbolDefinition::new(SymbolCode::parse(code).unwrap(), "", DataKind::Ticks)
}

fn codes(series: &[SymbolDefinition]) -> Vec<&str> {
    series.iter().map(|series| series.code.as_str()).collect()
}

#[test]
fn a_code_belongs_to_one_source_and_goes_with_it() {
    let store = Store::open_in_memory().unwrap();
    let changed = save(&store, source("one"), vec![series("AA"), series("BB")]).unwrap();
    assert!(changed.series.iter().all(|series| series.source == "one"));
    assert!(changed.dropped.is_empty());

    let taken = save(&store, source("two"), vec![series("BB")]).unwrap_err();
    assert!(matches!(taken, CatalogError::CodeTaken(code) if code.as_str() == "BB"));
    let twice = save(&store, source("two"), vec![series("CC"), series("CC")]).unwrap_err();
    assert!(matches!(twice, CatalogError::CodeTaken(_)));
    assert!(matches!(
        save(&store, source("two"), Vec::new()),
        Err(CatalogError::NoSeries)
    ));
    assert_eq!(store.data_sources().len(), 1);

    let changed = save(&store, source("one"), vec![series("BB")]).unwrap();
    assert_eq!(changed.dropped, [SymbolCode::parse("AA").unwrap()]);
    let _ = save(&store, source("two"), vec![series("AA")]).unwrap();

    let changed = remove(&store, "one").unwrap();
    assert_eq!(codes(&store.data_series()), ["AA"]);
    assert_eq!(changed.dropped, [SymbolCode::parse("BB").unwrap()]);
    assert_eq!(store.data_sources(), [source("two")]);
}

/// Every test of the process shares one list of series, and each keeps a catalogue of its own:
/// one that replaced the list took away what another test was reading, now and then.
#[test]
fn a_tests_catalogue_does_not_replace_the_series_other_tests_read() {
    crate::service::custom::add_for_test(series("SHARED_BY_TESTS"));
    let store = Store::open_in_memory().unwrap();
    save(&store, source("one"), vec![series("OF_ONE_STORE")])
        .unwrap()
        .activate()
        .unwrap();

    let library = crate::service::custom::library();
    let held = degenview_market::ports::series::SeriesLibrary::definitions(&*library);
    assert!(codes(&held).contains(&"SHARED_BY_TESTS"));
}

#[test]
fn a_removed_source_takes_its_secret_with_it_whatever_kind_it_is() {
    let request = RestSettings {
        url: "https://api.test/x".to_owned(),
        auth: Auth::Bearer,
        ..RestSettings::default()
    };
    let stream = StreamSettings {
        url: "wss://api.test/x".to_owned(),
        auth: Auth::Bearer,
        ..StreamSettings::default()
    };
    let format = Format::Ndjson;
    for (id, connector) in [
        (
            "catalog-web",
            Connector::Rest {
                request,
                format: format.clone(),
            },
        ),
        (
            "catalog-stream",
            Connector::Stream {
                stream: Box::new(stream),
                format: format.clone(),
            },
        ),
    ] {
        let store = Store::open_in_memory().unwrap();
        let origin = connector.secret_origin().unwrap();
        let held = SourceDefinition {
            connector,
            ..source(id)
        };
        let _ = save(&store, held, vec![series("AA")]).unwrap();
        let secrets = DataSecrets::shared();
        secrets.save(id, &origin, "k3y-k3y").unwrap();
        let _ = remove(&store, id).unwrap();
        assert_eq!(secrets.read(id, &origin), None, "{id}");
    }
}
