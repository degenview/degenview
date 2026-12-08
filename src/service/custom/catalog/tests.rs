use super::*;
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::source::Connector;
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
