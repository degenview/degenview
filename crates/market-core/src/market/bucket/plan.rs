//! How a source serves a timeframe from the candle lengths it has: itself when native, else by
//! folding the coarsest finer native one. Every provider plans through this, so what a source can
//! chart (`DataSource::serves`) and what its fetch asks for cannot drift apart.

use super::{DAY_MS, Grid};
use crate::{Kline, TimeUnit, Timeframe};

/// The most days a calendar month has, for sizing a fold that must hold a whole month.
const LONGEST_MONTH_DAYS: i64 = 31;

/// A target timeframe and the native candle length it is served from, cut on a [`Grid`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FoldPlan {
    target: Timeframe,
    base: Timeframe,
    grid: Grid,
}

impl FoldPlan {
    /// The plan for `target` over a source's `natives` on the UTC grid; `None` when none nests in
    /// it.
    pub fn new(target: Timeframe, natives: &[Timeframe]) -> Option<Self> {
        Self::in_grid(Grid::Utc, target, natives)
    }

    /// The plan for `target` over a source's `natives`, cut on `grid`.
    pub fn in_grid(grid: Grid, target: Timeframe, natives: &[Timeframe]) -> Option<Self> {
        Self::in_grid_cut(grid, target, natives, &[])
    }

    /// [`FoldPlan::in_grid`] for a source whose `session_cut` natives are cut as the grid cuts
    /// its own ([`Grid::fold_base_cut`]).
    pub fn in_grid_cut(
        grid: Grid,
        target: Timeframe,
        natives: &[Timeframe],
        session_cut: &[Timeframe],
    ) -> Option<Self> {
        grid.fold_base_cut(target, natives, session_cut)
            .map(|base| Self { target, base, grid })
    }

    /// Where the target's buckets are cut.
    pub fn grid(self) -> Grid {
        self.grid
    }

    pub fn target(self) -> Timeframe {
        self.target
    }

    /// The candle length the source is asked for.
    pub fn base(self) -> Timeframe {
        self.base
    }

    /// Whether the source has the target itself.
    pub fn is_native(self) -> bool {
        self.base == self.target
    }

    /// The most base candles one target candle holds (a month at its longest).
    pub fn per_target(self) -> usize {
        let candles = match (self.target.unit(), self.base.unit()) {
            (TimeUnit::Month, TimeUnit::Month) => {
                i64::from(self.target.count() / self.base.count())
            }
            (TimeUnit::Month, _) => {
                let longest = i64::from(self.target.count()) * LONGEST_MONTH_DAYS * DAY_MS;
                (longest + self.base.nominal_ms() - 1) / self.base.nominal_ms()
            }
            _ => self.target.nominal_ms() / self.base.nominal_ms(),
        };
        candles.max(1) as usize
    }

    /// The base candles to ask for to end with `limit` whole target candles: those, and one more
    /// target candle's worth for the fragment the start of the request cuts off. A native target
    /// is asked for as it is. A grid that leaves candles out asks for more, so what is left is
    /// still enough ([`Grid::fetch_slack`]).
    pub fn base_count(self, limit: usize) -> usize {
        let needed = if self.is_native() {
            limit
        } else {
            (limit + 1) * self.per_target()
        };
        needed * self.grid.fetch_slack(self.base)
    }

    /// `candles` (ascending, of the base length) as target candles: folded unless the source has the
    /// target itself. `truncated` says the series starts where a request stopped, not where the
    /// market began, so the fragment a fold makes of its first bucket is dropped. On the session
    /// grid the candles outside the session are left out either way.
    pub fn fold(self, candles: Vec<Kline>, truncated: bool) -> Vec<Kline> {
        if self.is_native() {
            self.grid.retain_traded(candles, self.target)
        } else {
            self.grid.fold(&candles, self.target, truncated)
        }
    }

    /// The newest `limit` target candles of `candles`, the source's answer to a request for
    /// `requested` base candles. An answer that fills the request was cut short of the market's
    /// beginning, so its first fold is a fragment and goes.
    pub fn shape(self, candles: Vec<Kline>, requested: usize, limit: usize) -> Vec<Kline> {
        let truncated = candles.len() >= requested;
        self.trimmed(candles, truncated, limit)
    }

    /// [`shape`](Self::shape) for a source that answers a time window, not a count: the window
    /// began at `since_ms`, so even a short answer is cut off when its first candle sits in a
    /// bucket that opened before the window did. The candles before `since_ms` may exist, so that
    /// bucket is a fragment, and an answer that is nothing else has no whole candle to show.
    ///
    /// A bucket opens before the window when its earliest base slot does: the bucket's start
    /// moved by the offset the provider stamps its base candles with (none for intraday bars,
    /// New York midnight for Alpaca's days and months), so the first bucket of a window that
    /// began at the first base bar is whole.
    pub fn shape_since(
        self,
        candles: Vec<Kline>,
        requested: usize,
        since_ms: i64,
        limit: usize,
    ) -> Vec<Kline> {
        let begins_inside = candles
            .first()
            .is_some_and(|first| since_ms > self.earliest_slot(first.open_time));
        let in_one_bucket = candles
            .first()
            .zip(candles.last())
            .is_some_and(|(a, b)| self.target_start(a.open_time) == self.target_start(b.open_time));
        if begins_inside && in_one_bucket {
            return Vec::new();
        }
        let truncated = candles.len() >= requested || begins_inside;
        self.trimmed(candles, truncated, limit)
    }

    /// The candles of `base` (ascending, of the base length) that fall in the same target bucket
    /// as the last one: the bars the forming candle is made of. Nothing when the source has the
    /// target itself, since then the candle is its own bar.
    pub fn newest_bucket(self, base: &[Kline]) -> Vec<Kline> {
        let Some(last) = base.last().filter(|_| !self.is_native()) else {
            return Vec::new();
        };
        let bucket = self.target_start(last.open_time);
        base.iter()
            .filter(|candle| self.target_start(candle.open_time) == bucket)
            .cloned()
            .collect()
    }

    /// Where the first base slot of the target bucket holding `open_time` sits: the bucket's start
    /// plus the offset the provider stamps base candles with.
    fn earliest_slot(self, open_time: i64) -> i64 {
        self.target_start(open_time) + open_time - self.grid.bucket_start_ms(self.base, open_time)
    }

    /// Open time of the target bucket that holds `t_ms`.
    fn target_start(self, t_ms: i64) -> i64 {
        self.grid.bucket_start_ms(self.target, t_ms)
    }

    fn trimmed(self, candles: Vec<Kline>, truncated: bool, limit: usize) -> Vec<Kline> {
        let mut shown = self.fold(candles, truncated);
        let skip = shown.len().saturating_sub(limit);
        shown.drain(..skip);
        shown
    }
}
