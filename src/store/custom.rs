//! The user's data sources and the series they feed. Their observations are in a file of their own
//! (`service::custom`); all of it stays on this computer.

use super::{Document, Store};
use degenview_data::source::SourceDefinition;
use degenview_data_core::SymbolDefinition;

const SERIES: &str = "data_series";
const SOURCES: &str = "data_source";

impl Document for SymbolDefinition {
    fn document_id(&self) -> String {
        self.code.to_string()
    }
}

impl Document for SourceDefinition {
    fn document_id(&self) -> String {
        self.id.clone()
    }
}

impl Store {
    pub fn data_series(&self) -> Vec<SymbolDefinition> {
        self.documents(SERIES)
    }

    pub fn data_sources(&self) -> Vec<SourceDefinition> {
        self.documents(SOURCES)
    }

    /// Keeps `sources` and `series` as all there are, both or neither.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "called by the Data Sources window")
    )]
    pub fn save_data_catalog(
        &self,
        sources: &[SourceDefinition],
        series: &[SymbolDefinition],
    ) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            self.replace_documents(SOURCES, sources)?;
            self.replace_documents(SERIES, series)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data::decode::Format;
    use degenview_data::mapping::{Mapping, ValueColumns};
    use degenview_data::source::Connector;
    use degenview_data_core::{DataKind, SymbolCode};

    #[test]
    fn sources_and_series_are_kept_in_their_order_with_everything_they_say() {
        let store = Store::open_in_memory().unwrap();
        let series = ["B_SERIES", "A_SERIES"].map(|code| {
            let mut definition =
                SymbolDefinition::new(SymbolCode::parse(code).unwrap(), "import", DataKind::Ticks);
            definition.currency = Some("EUR".to_owned());
            definition
        });
        let source = SourceDefinition {
            id: "import".to_owned(),
            name: "Ledger".to_owned(),
            enabled: false,
            connector: Connector::File {
                path: "/data/ledger.csv".to_owned(),
                format: Format::Csv {
                    delimiter: ';',
                    header: true,
                },
                watch: true,
            },
            mapping: Mapping::new(
                "date",
                ValueColumns::Ticks {
                    price: "eur".to_owned(),
                },
            ),
            aliases: Default::default(),
        };
        store
            .save_data_catalog(std::slice::from_ref(&source), &series)
            .unwrap();
        assert_eq!(store.data_series(), series);
        assert_eq!(store.data_sources(), [source]);
    }
}
