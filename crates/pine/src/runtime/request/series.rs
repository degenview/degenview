//! The series the code now runs on, and changing it for a request's.

use std::sync::Arc;

use crate::runtime::fast_hash::FastMap;
use crate::runtime::rewind::Log;
use crate::runtime::session::Session;
use crate::runtime::state::{LoggedBar, RuntimeState};
use crate::runtime::value::RuntimeValue;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// What belongs to the series the code now runs on: the chart's own, or, while a request's
/// expression runs, the requested one. Entering a request replaces it whole
/// ([`Session::exchange_series`]), so a fact of a series belongs here and nowhere else on the
/// session.
///
/// None of it is rolled back with an unconfirmed tick.
#[derive(Default)]
pub(crate) struct RunningSeries {
    /// The length of the series' bars in Pine's seconds (a month is 30 days): what
    /// `timeframe.in_seconds()` answers and what other timeframes are compared with. It is a length,
    /// not an extent: where a bar ends is [`Session::bar_end`].
    pub(crate) bar_seconds: f64,
    /// The confirmed bars of the series, kept only for a script that requests
    /// (`RequestPlan::keeps_bars`): a call site that did not run on a bar still has to see it
    /// (`replay_skipped_bars`). The chart's own bars, or the candles the request has completed.
    /// Only confirmed bars are in it, so a tick has nothing to roll back. Dropped when the run starts
    /// over.
    pub(crate) bars: Log<LoggedBar>,
    /// Every candle of the series, known before the run reached them: the chart's bars as
    /// `load_history` was given them, the live one that follows included as it stood then, or the
    /// candles of the request. A request with `lookahead_on` on a historical bar reads its
    /// higher-timeframe bar as it ended from these, and one still forming as it stood at the load
    /// (TradingView, BTCUSDT 4h with a `"D"` request: every bar of today reads the day's price at the
    /// moment the script was added, not the last closed bar's). None when the program asks for no
    /// lookahead (nothing is copied) or the bars did not come through `load_history`. Dropped by
    /// `Session::reset`, not by a replay that starts over.
    pub(crate) known: Option<Arc<Vec<Kline>>>,
    /// What only a requested series has; None on the chart's own.
    pub(super) requested: Option<Requested>,
}

/// What a requested series knows of itself and of the code that asked for it.
pub(super) struct Requested {
    /// How many `request.*` expressions the running code is inside of, this one included.
    pub(super) depth: usize,
    /// Where the series' market cuts its periods.
    pub(super) grid: Grid,
    /// The chart's own bar length, whatever the requests in between run on
    /// (`timeframe.main_period`).
    pub(super) chart_bar_seconds: f64,
    /// The variables of the code that made the request, which the expression may read.
    pub(super) globals: FastMap<String, RuntimeValue>,
}

impl RunningSeries {
    /// Whether a request's expression runs, not the chart's own code.
    pub(crate) fn is_requested(&self) -> bool {
        self.requested.is_some()
    }

    /// How many `request.*` expressions the running code is inside of.
    pub(super) fn depth(&self) -> usize {
        self.requested.as_ref().map_or(0, |series| series.depth)
    }

    /// The market grid of a requested series; None on the chart, whose own is the symbol's.
    pub(crate) fn requested_grid(&self) -> Option<Grid> {
        self.requested.as_ref().map(|series| series.grid)
    }

    /// The chart's own bar length, inside a request too.
    pub(crate) fn chart_bar_seconds(&self) -> f64 {
        self.requested
            .as_ref()
            .map_or(self.bar_seconds, |series| series.chart_bar_seconds)
    }

    /// The variable `name` of the code that made the running request.
    pub(crate) fn outer_variable(&self, name: &str) -> Option<&RuntimeValue> {
        self.requested.as_ref()?.globals.get(name)
    }
}

/// Everything of the session that a request's expression has its own of. `bar_index` and
/// `instructions` of `working` are the request's to advance.
pub(super) struct SeriesFrame {
    /// The bar-by-bar state: the chart's, or the call site's own.
    pub(super) working: RuntimeState,
    /// The `varip` values of the series.
    pub(super) intrabar: FastMap<String, RuntimeValue>,
    pub(super) series: RunningSeries,
}

impl Session {
    /// Exchanges the series now running with the one in `frame`. Entering a request and leaving it
    /// are the same exchange, so everything travels in both directions and nothing is left behind
    /// on an exit.
    pub(super) fn exchange_series(&mut self, frame: &mut SeriesFrame) {
        let SeriesFrame {
            working,
            intrabar,
            series,
        } = frame;
        std::mem::swap(&mut self.working, working);
        std::mem::swap(&mut self.intrabar, intrabar);
        std::mem::swap(&mut self.series, series);
    }
}
