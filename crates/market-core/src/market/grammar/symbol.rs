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

    /// The same market's candles over `session`'s hours, or the most of them it has
    /// ([`DataSource::session_held`]).
    pub fn in_session(mut self, session: SessionMode) -> Self {
        self.session = self.source.session_held(&self.id, session);
        self
    }

    /// What a series of `timeframe` is asked as: from a day up the regular session's candles,
    /// whatever hours the market was named with.
    pub fn for_timeframe(mut self, timeframe: Timeframe) -> Self {
        self.session = self.source.session_shown(&self.id, timeframe, self.session);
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

    /// How `timeframe` is made from this market's candles: the lengths its [`Listing`] serves (an
    /// option contract has fewer), cut on the hours the market keeps
    /// ([`DataSource::market_grid`]). Ask this, not the listing, where the market is known. A
    /// listing says which feed serves a market, not when it trades.
    pub fn plan(&self, timeframe: Timeframe) -> Option<FoldPlan> {
        let grid = self.grid();
        let natives = self
            .source
            .own_natives(&self.id, grid)
            .unwrap_or_else(|| self.listing().natives());
        let session_cut = self.source.session_cut_natives(&self.id, grid);
        FoldPlan::in_grid_cut(grid, timeframe, natives, session_cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_contract_folds_its_intraday_candles_from_the_minute() {
        let contract = VenueSymbol::new(DataSource::Yahoo, "AAPL261218C00200000");
        let share = VenueSymbol::new(DataSource::Yahoo, "AAPL");
        for length in [Timeframe::MINUTE_5, Timeframe::MINUTE_30, Timeframe::HOUR_1] {
            let plan = contract.plan(length).unwrap();
            assert_eq!(plan.base(), Timeframe::MINUTE_1, "{length}");
            assert_ne!(share.plan(length).unwrap().base(), Timeframe::MINUTE_1);
        }
        for length in [Timeframe::DAY_1, Timeframe::WEEK_1] {
            assert_eq!(contract.plan(length), share.plan(length), "{length}");
        }
    }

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
        // A formula keeps the hours of its legs, not of its source, and cTrader those of what each
        // name is.
        for source in DataSource::ALL
            .into_iter()
            .filter(|s| !matches!(s, DataSource::Formula | DataSource::CTrader))
        {
            for text in ["AAPL", "^GSPC", "BTCUSDT", "EUR_USD"] {
                let symbol = VenueSymbol::new(source, text);
                // Its shares (any id that is not a pair) follow the New York session, the one
                // market of a source whose others are cut on the UTC clock.
                let grid = if source == DataSource::TwelveData {
                    Grid::UsEquities
                } else {
                    source.grid()
                };
                assert_eq!(source.market_grid(symbol.as_str()), grid);
                for timeframe in lengths {
                    // A share's hour on Yahoo is its own, cut from the open (`own_natives`): any
                    // name that is not a listed index or contract is a share until Yahoo says not.
                    if source == DataSource::Yahoo
                        && text != "^GSPC"
                        && timeframe == Timeframe::HOUR_1
                    {
                        assert_eq!(symbol.plan(timeframe).unwrap().base(), Timeframe::HOUR_1);
                        continue;
                    }
                    // Its share's hours fold from the half hour the session grid cuts from.
                    if grid == Grid::UsEquities && timeframe == Timeframe::HOUR_1 {
                        assert_eq!(symbol.plan(timeframe).unwrap().base(), Timeframe::MINUTE_30);
                        continue;
                    }
                    // Its share is on the session grid, not the listing's UTC one.
                    if source == DataSource::TwelveData {
                        assert!(
                            symbol
                                .plan(timeframe)
                                .is_none_or(|plan| plan.grid() == Grid::UsEquities)
                        );
                        continue;
                    }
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
