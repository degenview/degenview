//! When a leg of a formula trades and where its bars are cut, as far as putting its intraday
//! candles beside another leg's needs it.

use crate::InstrumentId;
use crate::market::bucket::{Grid, gcd};
use crate::market::schedule::Schedule;

const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Hours {
    grid: Grid,
    open: Open,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Open {
    /// All week.
    Always,
    /// The sessions its grid is cut on.
    Sessions,
    Schedule(&'static Schedule),
    /// A currency pair on the UTC clock: from Sunday to Friday evening, to an hour its provider
    /// sets and this crate does not know.
    Weekdays,
    /// A metal, whichever clock its provider cuts its candles on: a Globex future's hours. Measured
    /// on biquote's gold, silver and platinum, 2026-12-22.
    Metal,
    /// Hours of its own, which are not known here: an index, an oil or a share quoted as a CFD.
    /// Those of one provider differ, but nearly all shut on the hour (biquote's three US indices,
    /// Japan's, Germany's, its oils and Apple, 2026-12-22; Hong Kong's index and gas do on a
    /// quarter).
    Unknown,
}

impl Hours {
    pub(super) fn of(leg: &InstrumentId) -> Self {
        let (source, symbol) = (leg.source, leg.symbol.as_str());
        let grid = source.market_grid(symbol);
        // A provider of currencies cuts its metals and indices on the forex day as well, and those
        // rest for some hours of it.
        let has_sessions = grid.is_us_session()
            || grid.is_forex_day() && (!source.is_forex() || source.is_currency_pair(symbol));
        let open = if let Some(schedule) = source.schedule(symbol) {
            Open::Schedule(schedule)
        } else if has_sessions {
            Open::Sessions
        } else if source.is_spot_metal(symbol) {
            Open::Metal
        } else if source.open_week(symbol, grid).days == 7 {
            Open::Always
        } else if source.is_currency_pair(symbol) {
            Open::Weekdays
        } else {
            Open::Unknown
        };
        Self { grid, open }
    }

    pub(super) fn grid(self) -> Grid {
        self.grid
    }

    /// Whether the two start their intraday bars at the same moments, whenever each trades.
    pub(super) fn cut_like(self, other: Self) -> bool {
        // Those that only shut at other times: at the weekend, on the holidays of Toronto.
        let clock = |grid| match grid {
            Grid::WeekdayUtc => Grid::Utc,
            Grid::Toronto => Grid::UsEquities,
            grid => grid,
        };
        clock(self.grid) == clock(other.grid)
    }

    /// Whether the two trade at the same times, as far as is known, and cut their bars at the same
    /// moments.
    pub(super) fn same(self, other: Self) -> bool {
        self == other && self.open != Open::Unknown
    }

    /// Whether [`Self::trades_at`] can tell when the market trades.
    pub(super) fn are_known(self) -> bool {
        !matches!(self.open, Open::Weekdays | Open::Unknown)
    }

    /// Whether the market trades at `t_ms`; true where that is not known. An exchange's holidays
    /// are not asked: it has no candle on one.
    pub(super) fn trades_at(self, t_ms: i64) -> bool {
        match self.open {
            Open::Always | Open::Weekdays | Open::Unknown => true,
            Open::Schedule(schedule) => schedule.is_open(t_ms),
            Open::Sessions if self.grid.is_us_session() => self.grid.is_open(t_ms),
            Open::Sessions => self.grid.trades_at(t_ms),
            Open::Metal => Grid::Globex.trades_at(t_ms),
        }
    }

    /// Whether this market trades all through every session of `other`, or not at all in it.
    /// `^VIX` runs from before New York's open to past its close, half days included. A
    /// currency pair shuts from Friday 17:00 to Sunday 17:00 New York and a Globex future for the
    /// hour after 17:00 besides, when no exchange with sessions known here is open.
    pub(super) fn spans(self, other: Self) -> bool {
        let exchange = match other.open {
            Open::Schedule(_) => true,
            Open::Sessions => !matches!(other.grid, Grid::Forex | Grid::Globex),
            _ => false,
        };
        // Not Toronto's sessions or Bogotá's: they go on where New York has a half day.
        if self.open == Open::Sessions && self.grid == Grid::CboeFull {
            return other.open == Open::Sessions && other.grid == Grid::UsEquities;
        }
        if self.keeps_globex_hours() {
            return exchange || other.keeps_globex_hours();
        }
        match self.open {
            Open::Always => true,
            Open::Weekdays => exchange || other.keeps_globex_hours(),
            Open::Sessions => self.grid == Grid::Forex && (exchange || other.keeps_globex_hours()),
            Open::Metal | Open::Schedule(_) | Open::Unknown => false,
        }
    }

    fn keeps_globex_hours(self) -> bool {
        self.open == Open::Metal || self.open == Open::Sessions && self.grid == Grid::Globex
    }

    /// The longest length that fits a whole number of times between a UTC midnight and every
    /// moment the market opens, shuts or starts counting its bars, an hour at most: candles of it
    /// lie inside the market's hours and bars whole.
    pub(super) fn step_ms(self) -> i64 {
        let open = match self.open {
            Open::Schedule(schedule) => schedule.step_ms(),
            _ => HOUR_MS,
        };
        gcd(open, self.grid.step_ms())
    }
}

#[cfg(test)]
mod tests;
