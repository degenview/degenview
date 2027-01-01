//! The chart bar a request is evaluated for, and the `barstate.*` it gives the requested candles.

use crate::runtime::session::Session;
use crate::runtime::types::BarFlags;
use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// The chart bar a request is evaluated for, which decides the request's `barstate.*`: the series
/// the expression runs on is the same run, so a candle is realtime when the chart bar is and the
/// candle does not end before the chart bar opens (an older candle caught up on a live bar is
/// history), and it is the last when it holds the chart bar's final instant.
#[derive(Clone, Copy)]
pub(super) struct ChartBar {
    /// When the chart bar opens; `i64::MAX` for history before the chart's first bar.
    start: i64,
    /// When the chart bar closes (exclusive), where its bucket ends: a bar that does not divide the
    /// day is cut at midnight. `i64::MIN` for history before the chart's first bar.
    pub(super) end: i64,
    /// Where the chart's last bar closes (`i64::MIN` when it is not known): the candle that holds
    /// that instant is the last of the series (`barstate.islast`), whichever chart bar reads it.
    last_end: i64,
    /// Where the history the chart was loaded with ends, when it is known: with a live bar it is the
    /// moment the script was loaded (`LoadedHistory`). The candle that closed last by then is
    /// the request's last confirmed history bar (`barstate.islastconfirmedhistory`), and a candle
    /// that ends after it is realtime on a realtime chart bar.
    history_end: Option<i64>,
    /// Where the history the session was loaded with ends (`LoadedHistory`), None when it
    /// was never loaded as one: a candle that closed by then is confirmed (`barstate.isconfirmed`).
    loaded_end: Option<i64>,
    pub(super) realtime: bool,
    /// Whether this is the chart bar's first tick (`barstate.isnew`); true on history.
    new: bool,
    /// Whether the chart bar closes with this execution, so nothing done on it is rolled back.
    pub(super) confirmed: bool,
    /// Where the market of the series being read cuts its buckets: the chart's own, or another
    /// symbol's.
    series_grid: Grid,
    /// The candles of the series, when the provider holds them (a finer or a foreign request): its
    /// last candle, and the last that closed by the history's end, are not where the chart's own
    /// buckets would put them (a stock has no candle between the close and the next open).
    candles: Option<SeriesEdges>,
}

/// The candles of a requested series that `barstate.islast` and `barstate.islastconfirmedhistory`
/// name, by open time.
#[derive(Clone, Copy)]
pub(super) struct SeriesEdges {
    last: i64,
    last_confirmed: Option<i64>,
}

impl ChartBar {
    /// History the chart does not show: the candles before its first bar.
    pub(super) const BEFORE_CHART: Self = Self {
        start: i64::MAX,
        end: i64::MIN,
        last_end: i64::MIN,
        history_end: None,
        loaded_end: None,
        realtime: false,
        new: true,
        confirmed: true,
        series_grid: Grid::Utc,
        candles: None,
    };

    /// The bar `bar` runs as. `history_end` is [`Session::history_end`]; without it the chart bar
    /// that is the last confirmed history one ends the history. `last_bar_time` is where the chart's
    /// last bar opens, when known; without it only the bar that is the last one has the last candle.
    pub(super) fn of(
        grid: Grid,
        bar: &Kline,
        seconds: f64,
        flags: &BarFlags,
        history_end: Option<i64>,
        last_bar_time: Option<i64>,
    ) -> Self {
        let end = Self::end_of(grid, bar, seconds);
        let last_end = flags
            .is_last
            .then_some(end)
            .or_else(|| last_bar_time.map(|open| time::bucket::bar_end(grid, open, seconds)))
            .unwrap_or(i64::MIN);
        Self {
            start: bar.open_time,
            end,
            last_end,
            history_end: history_end.or(flags.is_last_confirmed_history.then_some(end)),
            loaded_end: history_end,
            realtime: flags.is_realtime,
            new: flags.is_new,
            confirmed: flags.is_confirmed,
            series_grid: grid,
            candles: None,
        }
    }

    /// This chart bar reading the series `candles` of `interval` seconds, cut on `series_grid`.
    /// `series_end` is where that series' history ends ([`Session::history_end_for`]).
    pub(super) fn reading(
        mut self,
        candles: &[Kline],
        interval: f64,
        series_grid: Grid,
        series_end: Option<i64>,
    ) -> Self {
        if self.loaded_end.is_some() {
            self.history_end = series_end;
            self.loaded_end = series_end;
        }
        let edges = candles.last().map(|last| SeriesEdges {
            last: last.open_time,
            last_confirmed: self.history_end.and_then(|end| {
                let closed = candles.partition_point(|candle| {
                    time::bucket::end(series_grid, candle.open_time, interval) <= end
                });
                closed.checked_sub(1).map(|index| candles[index].open_time)
            }),
        });
        Self {
            candles: edges,
            series_grid,
            ..self
        }
    }

    /// Whether `candle` of `interval` seconds is complete in the data this run was loaded with: it
    /// ended by the history's end (always, when that is not known). The one still forming on a live
    /// chart bar is not, so it is read as a tick and is not confirmed.
    pub(super) fn has_closed(&self, candle: &Kline, interval: f64) -> bool {
        self.loaded_end.is_none_or(|end| {
            time::bucket::end(self.series_grid, candle.open_time, interval) <= end
        })
    }

    /// A confirmed chart bar before the one now running, replayed for a site the call skipped.
    pub(super) fn replayed(
        grid: Grid,
        bar: &Kline,
        seconds: f64,
        history_end: Option<i64>,
    ) -> Self {
        Self {
            start: bar.open_time,
            end: Self::end_of(grid, bar, seconds),
            history_end,
            loaded_end: history_end,
            series_grid: grid,
            ..Self::BEFORE_CHART
        }
    }

    /// Where the bar closes: the end of its bucket, which is not `open_time + seconds` for a length
    /// that does not divide the day (a 5h bar opened at 20:00 closes at midnight) or a calendar month.
    pub(super) fn end_of(grid: Grid, bar: &Kline, seconds: f64) -> i64 {
        time::bucket::bar_end(grid, bar.open_time, seconds)
    }

    /// The bar states of `candle`, a candle of `interval` seconds, evaluated for this chart bar.
    ///
    /// The last confirmed history bar and the last bar belong to the requested series, not to the
    /// chart bar. The last confirmed history bar is the last candle that closed with the history,
    /// so the one whose successor is not history (a `"1D"` request on a 4h chart, probe P12), and
    /// the last bar is the series' final candle: the one that holds the chart's last instant (a
    /// `"1D"` request with `lookahead_on` reads it on every chart bar of the day, probes A and R4).
    /// A series the provider holds names them by its candles (`SeriesEdges`).
    ///
    /// A candle is realtime on a realtime chart bar when it ends after the history did: one that
    /// closed before the script was loaded is history even inside the live chart bar (probe S2: of
    /// the 15m candles of a live 4h bar only the one forming at load was realtime).
    ///
    /// A candle is new on history and on the first tick of the chart bar that opens it: a chart bar
    /// that starts inside a candle sees that candle as already running.
    ///
    /// A candle is confirmed once it closed, and on history also while it develops (`lookahead_on`)
    /// when it closes by the history's end: the candle is complete in the data, whichever chart bar
    /// reads it. The one still open at the history's end, and one developing in real time, is not
    /// (TradingView-measured: a completed month reads 1 from every chart bar inside it, the final
    /// incomplete month 0, probes A and B; a developing day on a 4h history reads 1, probe R1).
    pub(super) fn flags_of(
        &self,
        candle: &Kline,
        interval: f64,
        commit: bool,
        is_first: bool,
    ) -> BarFlags {
        let candle_end = time::bucket::end(self.series_grid, candle.open_time, interval);
        let (is_last, is_last_confirmed_history) = match self.candles {
            Some(edges) => (
                candle.open_time == edges.last,
                edges.last_confirmed == Some(candle.open_time),
            ),
            None => (
                candle.open_time < self.last_end && self.last_end <= candle_end,
                self.history_end.is_some_and(|end| {
                    candle_end <= end
                        && time::bucket::following_end(self.series_grid, candle.open_time, interval)
                            > end
                }),
            ),
        };
        let is_realtime =
            self.realtime && candle_end > self.start.max(self.history_end.unwrap_or(i64::MIN));
        BarFlags {
            is_first,
            is_last,
            is_history: !is_realtime,
            is_realtime,
            is_new: !is_realtime || (self.new && candle.open_time >= self.start),
            is_confirmed: commit || self.loaded_end.is_some_and(|end| candle_end <= end),
            is_last_confirmed_history,
        }
    }
}

impl Session {
    /// The chart bar `bar` that a request now runs for.
    pub(super) fn chart_bar(&self, bar: &Kline, flags: &BarFlags) -> ChartBar {
        // Inside a request the chart's last bar is not the running series' own: the series' last is
        // the last of its known candles, when they are kept, so that a value read ahead has the same
        // flags whichever bar of the series asks for it; otherwise only the flags say.
        // Nor is it known when it is this bar (a run that is not a loaded history takes each bar as
        // the last so far): the flags say too.
        let series_last = if !self.series.is_requested() {
            self.last_bar_time
        } else {
            self.series
                .known
                .as_ref()
                .and_then(|known| known.last())
                .map(|last| last.open_time)
        };
        let last_bar_time = series_last.filter(|last| *last > bar.open_time);
        ChartBar::of(
            self.symbol.grid,
            bar,
            self.series.bar_seconds,
            flags,
            self.history_end(),
            last_bar_time,
        )
    }
}
