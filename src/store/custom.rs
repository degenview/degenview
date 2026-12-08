//! The descriptions of the user's own series. Their observations are in a file of their own
//! (`service::custom`); both stay on this computer.

use super::{Document, Store};
use degenview_data_core::SymbolDefinition;

const TABLE: &str = "data_series";

impl Document for SymbolDefinition {
    fn document_id(&self) -> String {
        self.code.to_string()
    }
}

impl Store {
    pub fn data_series(&self) -> Vec<SymbolDefinition> {
        self.documents(TABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data_core::{DataKind, SymbolCode};

    #[test]
    fn series_are_kept_in_their_order_with_everything_they_say() {
        let store = Store::open_in_memory().unwrap();
        let series = ["B_SERIES", "A_SERIES"].map(|code| {
            let mut definition =
                SymbolDefinition::new(SymbolCode::parse(code).unwrap(), "import", DataKind::Ticks);
            definition.currency = Some("EUR".to_owned());
            definition
        });
        store.replace_documents(TABLE, &series).unwrap();
        assert_eq!(store.data_series(), series);
    }
}
