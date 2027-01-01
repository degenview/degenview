//! What a session keeps for the script's requests as a whole. What one call site remembers of one
//! series is its `SecuritySite`, in the state a tick rolls back.

use crate::compiler::program::CompiledProgram;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::security_slice::CallPath;
use crate::runtime::session::IntrabarObject;
use crate::runtime::state::SiteId;
use crate::runtime::support::SecurityDataProvider;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

use super::plan::RequestPlan;
use super::source::SeriesSource;

/// The requests of a session. Nothing here is rolled back with an unconfirmed tick. A run that
/// starts over ([`Self::restart_run`]) forgets what its call sites asked for and the asks that
/// failed; loading the history anew ([`Self::unload_chart`] too) also forgets the provider's answers
/// and the chart's bars.
pub(crate) struct Requests {
    pub(crate) plan: RequestPlan,
    pub(crate) source: SeriesSource,
    /// The calls of the script's functions now running, outermost first: which slice a request
    /// takes.
    pub(crate) call_path: CallPath,
    /// What the call sites have asked for. Kept by a tick, dropped when the run starts over.
    pub(super) asked: AskedFor,
    /// The requests now running, outermost first.
    pub(super) path: Vec<SiteId>,
    pub(super) carried: CarriedCandles,
    /// When each bar of the chart opens, past and (from `load_history`) future, kept with the
    /// series' bars (`RequestPlan::keeps_bars`): `calc_bars_count` counts buckets in it. Kept when a
    /// failed replay starts over, as the chart's bars are the same.
    pub(super) bar_opens: Vec<i64>,
    /// Whether this run has said that it ignores a look ahead. Kept when a failed replay starts
    /// over, as the logs are.
    pub(super) lookahead_warned: bool,
}

impl Requests {
    pub(crate) fn new(
        program: &CompiledProgram,
        grid: Grid,
        provider: Option<Box<dyn SecurityDataProvider>>,
    ) -> Self {
        Self {
            plan: RequestPlan::of(program, grid),
            source: SeriesSource::new(provider),
            call_path: Vec::new(),
            asked: AskedFor::default(),
            path: Vec::new(),
            carried: CarriedCandles::default(),
            bar_opens: Vec::new(),
            lookahead_warned: false,
        }
    }

    /// Back to before the first bar, over the same chart.
    pub(crate) fn restart_run(&mut self) {
        self.asked = AskedFor::default();
        self.path.clear();
        self.carried = CarriedCandles::default();
        self.source.forget_failures();
    }

    /// The history is about to be loaded anew, after [`Self::restart_run`].
    pub(crate) fn unload_chart(&mut self) {
        self.source.restart();
        self.bar_opens.clear();
        self.lookahead_warned = false;
    }

    /// The chart is loaded with `bars`, and a live one opening at `live` that is its newest, though
    /// it has not run.
    pub(crate) fn chart_loaded(&mut self, bars: &[Kline], live: Option<i64>) {
        if self.plan.keeps_bars {
            self.bar_opens = bars.iter().map(|bar| bar.open_time).chain(live).collect();
        }
    }

    /// The chart's bar opening at `open_time` runs.
    pub(crate) fn chart_bar_opened(&mut self, open_time: i64) {
        if self.plan.keeps_bars && self.bar_opens.last().is_none_or(|last| open_time > *last) {
            self.bar_opens.push(open_time);
        }
    }

    /// The chart bar opening at `open_time` is confirmed.
    pub(crate) fn chart_bar_confirmed(&mut self, open_time: i64) {
        self.carried.drop_closed(open_time);
    }

    /// How many candles of requests have something kept for their next live tick.
    #[cfg(test)]
    pub(crate) fn carried_candles(&self) -> usize {
        self.carried
            .0
            .values()
            .map(std::collections::HashMap::len)
            .sum()
    }
}

/// What the call sites of a run have asked for.
#[derive(Default)]
pub(super) struct AskedFor {
    /// Every series asked for: a [`SiteId`] names one by its index, so a call does not copy its
    /// symbol on every bar. Never rolled back, so the ids stay.
    series: Vec<AskedSeries>,
    /// The `simple` arguments each call site first passed.
    options: FastMap<usize, RequestOptions>,
}

/// The series a request asks for, which decides what its state holds.
struct AskedSeries {
    symbol: String,
    /// The requested bar length, as `f64::to_bits`.
    interval: u64,
}

/// The arguments TradingView takes as `simple`: a call site passes the same ones on every bar.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct RequestOptions {
    pub(super) gaps_on: bool,
    pub(super) lookahead_on: bool,
    /// `calc_bars_count`: the newest candles of the requested timeframe the request evaluates. 0 is
    /// every one.
    pub(super) recent_bars: usize,
}

impl RequestOptions {
    /// Whether the chart bar carries the requested value: every bar without `gaps_on`, whose other
    /// bars are `na`. That is the bar that closes the candle, which on the live bar is the developing
    /// candle's value; with `lookahead_on` the one that opens it (TradingView probe S6b, BTCUSDT 1h
    /// and a 120 request: `-60 / na / -60` and `na / 0 / na` over the last three bars, own symbol
    /// and another alike). `fresh` is a candle completed on the bar, including one the chart skipped
    /// the last bar of.
    pub(super) fn carries_value(&self, fresh: bool, opens: bool, closes: bool) -> bool {
        !self.gaps_on
            || if self.lookahead_on {
                opens
            } else {
                fresh || closes
            }
    }
}

impl AskedFor {
    /// The index of `symbol` at `interval` seconds among the series asked for.
    pub(super) fn series_index(&mut self, symbol: &str, interval: f64) -> usize {
        let interval = interval.to_bits();
        self.series
            .iter()
            .position(|known| known.interval == interval && known.symbol == symbol)
            .unwrap_or_else(|| {
                self.series.push(AskedSeries {
                    symbol: symbol.to_owned(),
                    interval,
                });
                self.series.len() - 1
            })
    }

    /// The name of the argument in `passed` that differs from what the call site `key` first
    /// passed.
    pub(super) fn changed_option(
        &mut self,
        key: usize,
        passed: RequestOptions,
    ) -> Option<&'static str> {
        let first = *self.options.entry(key).or_insert(passed);
        if first.gaps_on != passed.gaps_on {
            Some("gaps")
        } else if first.lookahead_on != passed.lookahead_on {
            Some("lookahead")
        } else if first.recent_bars != passed.recent_bars {
            Some("calc_bars_count")
        } else {
            None
        }
    }
}

/// What the last live tick of each request's candle left for the next one, by the call sites that
/// lead to the request and then by the candle's open time: what `Session::intrabar_objects` is to
/// the chart's own bar. Not part of a site's own state, which a rewind may drop with the site.
#[derive(Default)]
pub(super) struct CarriedCandles(FastMap<Vec<SiteId>, FastMap<i64, CarriedCandle>>);

struct CarriedCandle {
    /// Where the candle closes.
    end: i64,
    objects: Vec<IntrabarObject>,
}

impl CarriedCandles {
    /// What the last live tick of the candle opening at `open_time` left. A candle committed on a
    /// chart tick that is not the bar's last is rolled back with the chart and committed `again` on
    /// the next, so it is left in place for that one.
    pub(super) fn take(
        &mut self,
        path: &[SiteId],
        open_time: i64,
        again: bool,
    ) -> Option<Vec<IntrabarObject>> {
        let candles = self.0.get_mut(path)?;
        if again {
            candles.get(&open_time).map(|kept| kept.objects.clone())
        } else {
            candles.remove(&open_time).map(|kept| kept.objects)
        }
    }

    /// Keeps `objects` for the next tick of the candle that opens at `open_time` and closes at
    /// `end`: the candle's commit takes it. Most scripts have none: they cost no entry.
    pub(super) fn keep(
        &mut self,
        path: &[SiteId],
        open_time: i64,
        end: i64,
        objects: Vec<IntrabarObject>,
    ) {
        if !objects.is_empty() {
            self.0
                .entry(path.to_vec())
                .or_default()
                .insert(open_time, CarriedCandle { end, objects });
        }
    }

    /// Drops what is left for candles that closed before the chart bar now confirmed opened: they
    /// have taken it, or never will, as a request that is not called when its candle commits.
    fn drop_closed(&mut self, bar_open: i64) {
        self.0.retain(|_, candles| {
            candles.retain(|_, kept| kept.end > bar_open);
            !candles.is_empty()
        });
    }
}
