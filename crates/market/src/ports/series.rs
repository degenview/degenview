//! The user's own series: what they are, and where their observations are kept.

use degenview_data_core::{ObservationStore, StoreError, SymbolDefinition};
use std::sync::Arc;

pub trait SeriesLibrary: Send + Sync {
    /// Every series the user has set up.
    fn definitions(&self) -> Arc<[SymbolDefinition]>;

    /// Where their observations are kept; an error when that cannot be opened.
    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError>;
}
