//! A user's own data series, as DegenView understands them: how a series is named
//! ([`SeriesRef`]) and described ([`SymbolDefinition`]), what one [`Observation`] holds, what was
//! known when ([`history`]), how observations become candles ([`candles`]), and the storage a
//! host provides for them ([`ObservationStore`]).
//!
//! No I/O, no threads, no clock and no words for a person, so the same rules hold in the desktop
//! app, a phone app and a browser. How data is fetched and decoded is `degenview-data`'s business.
//! docs/custom-data.md.

mod code;
mod definition;
pub mod history;
mod inspect;
mod observation;
mod resample;
mod status;
mod store;
mod zone;

pub use code::{FieldName, NameError, SeriesRef, SymbolCode};
pub use definition::{
    Availability, Classification, DataKind, DefinitionError, QuoteSide, SessionCalendar,
    SymbolDefinition,
};
pub use inspect::{Inspection, Pause, inspect};
pub use observation::{Observation, ObservationError, Scanned, Values};
pub use resample::{CandleCache, CandleQuery, ReadError, candles, latest_value, resample, serves};
pub use status::{ConnectionState, SourceStatus};
pub use store::{Change, Coverage, MemoryStore, ObservationStore, Range, StoreError, WriteOutcome};
pub use zone::{ZoneError, zone_rules};
