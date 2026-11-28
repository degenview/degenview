//! A market's id as its venue's API takes it, worked out once.

use super::of;
use crate::model::exchange::Market;
use crate::model::{DataSource, Listing};

/// What a venue is asked for: the market's id in its venue's grammar (`BTC`, `btcusdt` and
/// `BTC/USDT` are Binance's `BTCUSDT`), built where text a person typed or a file saved becomes a
/// request, so that the venue never has to guess how it was spelled. It is the part of
/// [`crate::model::InstrumentId::key`] after the venue's slug, so what is filed under a market and what is
/// asked of its venue are one spelling, and which market it is (`market`) is read from that one
/// spelling alone.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct VenueSymbol {
    source: DataSource,
    id: String,
}

impl VenueSymbol {
    pub fn new(source: DataSource, text: &str) -> Self {
        Self {
            source,
            id: of(source).id(text.trim()),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.id
    }

    pub fn source(&self) -> DataSource {
        self.source
    }

    /// Which of its venue's markets this is.
    pub fn market(&self) -> Market {
        of(self.source).market(&self.id)
    }

    pub fn listing(&self) -> Listing {
        Listing::new(self.source, self.market())
    }
}
