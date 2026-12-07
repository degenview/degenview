//! A market's id as its venue's API takes it, worked out once.

use super::of;
use crate::exchange::Market;
use crate::market::bucket::{FoldPlan, Grid};
use crate::market::session::SessionMode;
use crate::{DataSource, Listing, Timeframe};

/// What a venue is asked for: the market's id in its venue's grammar (`BTC`, `btcusdt` and
/// `BTC/USDT` are Binance's `BTCUSDT`), built where text a person typed or a file saved becomes a
/// request, so that the venue never has to guess how it was spelled. It is the part of
/// [`crate::InstrumentId::key`] after the venue's slug, so what is filed under a market and what is
/// asked of its venue are one spelling, and which market it is (`market`) is read from that one
/// spelling alone.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct VenueSymbol {
    source: DataSource,
    id: String,
    /// Which hours of its day are asked for.
    session: SessionMode,
}

impl VenueSymbol {
    pub fn new(source: DataSource, text: &str) -> Self {
        Self {
            source,
            id: of(source).id(text.trim()),
            session: SessionMode::Regular,
        }
    }

    /// The same market's candles over `session`'s hours. A market with no such hours keeps the
    /// ones it has ([`DataSource::session_grid`]).
    pub fn in_session(mut self, session: SessionMode) -> Self {
        self.session = if self.source.sessions(&self.id).contains(&session) {
            session
        } else {
            SessionMode::Regular
        };
        self
    }

    /// What a series of `timeframe` is asked as: from a day up the regular session's candles,
    /// whatever hours the market was named with.
    pub fn for_timeframe(mut self, timeframe: Timeframe) -> Self {
        self.session = self
            .source
            .session_shown(&self.id, timeframe, self.session);
        self
    }

    pub fn session(&self) -> SessionMode {
        self.session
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

    /// Where this market's candles are cut ([`DataSource::market_grid`]).
    pub fn grid(&self) -> Grid {
        self.source.session_grid(&self.id, self.session)
    }

    /// How `timeframe` is made from this market's candles: the lengths its [`Listing`] serves, cut
    /// on the hours the market keeps ([`DataSource::market_grid`]). Ask this, not the listing,
    /// where the market is known. A listing says which feed serves a market, not when it trades.
    pub fn plan(&self, timeframe: Timeframe) -> Option<FoldPlan> {
        FoldPlan::in_grid(self.grid(), timeframe, self.listing().natives())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A market on its source's hours is made as its source's are.
    #[test]
    fn a_market_is_made_from_the_candles_its_source_makes_it_from() {
        let lengths = [
            Timeframe::SECOND_1,
            Timeframe::MINUTE_1,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
            Timeframe::DAY_1,
            Timeframe::WEEK_1,
        ];
        for source in DataSource::ALL {
            for text in ["AAPL", "^GSPC", "BTCUSDT", "EUR_USD"] {
                let symbol = VenueSymbol::new(source, text);
                assert_eq!(source.market_grid(symbol.as_str()), source.grid());
                for timeframe in lengths {
                    assert_eq!(
                        symbol.plan(timeframe),
                        symbol.listing().plan(timeframe),
                        "{source:?} {text}"
                    );
                }
            }
        }
    }
}
