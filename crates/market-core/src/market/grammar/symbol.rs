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

    /// The end of the stamps of this market's `timeframe` candles that open before `end_ms`. The
    /// two differ for the days of a market that opens in the evening and whose venue dates them at
    /// the UTC midnight after it ([`Grid::dated_end_ms`]): a Yahoo future or currency pair.
    pub fn stamps_end_ms(&self, timeframe: Timeframe, end_ms: i64) -> i64 {
        if timeframe.is_intraday() || !self.has_whole_evening_days() {
            return end_ms;
        }
        self.grid().dated_end_ms(end_ms)
    }

    /// Whether the market's day is the forex trading day and comes whole from its venue, or is made
    /// of such days by a formula, which dates them all at UTC midnight. A day folded from shorter
    /// candles (Tiingo's) is stamped at its open, and a later end would put more of them in it.
    fn has_whole_evening_days(&self) -> bool {
        let legs = self.source.legs(&self.id);
        if !legs.is_empty() {
            return legs
                .iter()
                .all(|leg| leg.venue_symbol().has_whole_evening_days());
        }
        self.grid().is_forex_day()
            && self
                .plan(Timeframe::DAY_1)
                .is_some_and(|plan| plan.is_native())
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

    #[test]
    fn a_day_dated_at_the_midnight_after_its_open_is_within_reach_from_its_open_on() {
        const HOUR_MS: i64 = 3_600_000;
        // Tuesday 15 December 2026, 00:00 UTC: Monday 19:00 in New York.
        let tuesday = crate::calendar::days_from_civil(2026, 12, 15) * 24 * HOUR_MS;
        let end = |source, id: &str, timeframe, end_ms| {
            VenueSymbol::new(source, id).stamps_end_ms(timeframe, end_ms)
        };
        let (day, week) = (Timeframe::DAY_1, Timeframe::WEEK_1);
        let dated = [
            (DataSource::Yahoo, "ES=F", 1),
            (DataSource::Yahoo, "ZC=F", -1),
            (DataSource::Yahoo, "EURUSD=X", 2),
            (DataSource::Formula, "YAHOO:GC=F/YAHOO:EURUSD=X", 1),
        ];
        for (source, id, hours_before) in dated {
            let opens = tuesday - hours_before * HOUR_MS;
            for timeframe in [day, week] {
                assert_eq!(
                    end(source, id, timeframe, opens),
                    opens,
                    "{id}, not open yet"
                );
                let reached = end(source, id, timeframe, opens + 1);
                assert_eq!(reached, (opens + 1).max(tuesday + 1), "{id}");
                // Past the midnight the stamps and the clock agree again.
                let noon = tuesday + 12 * HOUR_MS;
                assert_eq!(end(source, id, timeframe, noon), noon, "{id}");
            }
            assert_eq!(end(source, id, Timeframe::HOUR_1, opens + 1), opens + 1);
        }
        // Stamped when they open, cut at midnight, or folded from candles the end would let in.
        let evening = tuesday - HOUR_MS / 2;
        for (source, id) in [
            (DataSource::Yahoo, "AAPL"),
            (DataSource::Binance, "BTCUSDT"),
            (DataSource::Tiingo, "eurusd"),
            (DataSource::Formula, "YAHOO:GC=F/BINANCE:BTCUSDT"),
        ] {
            assert_eq!(end(source, id, day, evening), evening, "{id}");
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
        // A formula keeps the hours of its legs, not of its source.
        for source in DataSource::ALL
            .into_iter()
            .filter(|s| *s != DataSource::Formula)
        {
            for text in ["AAPL", "^GSPC", "BTCUSDT", "EUR_USD"] {
                let symbol = VenueSymbol::new(source, text);
                // Its shares (any id that is not a pair) follow the New York session, the one
                // market of a source whose others are cut on the UTC clock.
                let grid = if matches!(source, DataSource::TwelveData | DataSource::DxFeed) {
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
                    if matches!(source, DataSource::TwelveData | DataSource::DxFeed) {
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
