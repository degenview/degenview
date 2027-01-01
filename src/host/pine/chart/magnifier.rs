//! The bar magnifier of a strategy on a chart: which shorter timeframes can refine the chart's
//! bars, and the candles of the one in use, fetched over the chart's bars on the market's request
//! lane and capped as a background backtest caps them, so a chart never holds unbounded history.

use crate::clock::now_ms;
use crate::host::pine::backtest::{
    MAX_MAGNIFIER_BARS, MAX_MARKETS, RangeFetch, magnifier_problem, spot_proxy,
};
use crate::model::pine::strategy_properties::BarMagnifier;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use degenview_market::error::ErrorKind;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use degenview_pine::strategy::magnifier::Magnifier;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most lower-timeframe candles one strategy on a chart holds: a backtest's share for one of
/// its markets. The newest are kept, where the person looks.
pub const CHART_MAGNIFIER_BARS: usize = MAX_MAGNIFIER_BARS / MAX_MARKETS;

/// The candles one request asks for: a page, after which the market's lane takes its other
/// requests before the next.
const PAGE_CANDLES: usize = 20_000;

/// Why a chart offers no bar magnifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unavailable {
    /// Its bars are built from price (Renko, Kagi, …), not cut from time.
    PriceBased,
    /// No shorter timeframe divides its bars evenly (or the chart has no timeframe).
    NoShorterTimeframe,
    /// Its market's source has no candles of a shorter timeframe to give (the user's own data, a
    /// formula, a market that only has the chart's).
    Source,
}

impl Unavailable {
    /// Why, in English, for an agent.
    pub fn reason(self) -> &'static str {
        match self {
            Self::PriceBased => "its bars are built from price, as on Renko",
            Self::NoShorterTimeframe => "no shorter timeframe divides its bars evenly",
            Self::Source => "its market has no candles at a shorter timeframe",
        }
    }
}

/// The timeframes whose candles can refine the bars of `source`'s `symbol` on `timeframe`, the
/// longest first: shorter, dividing each bar evenly, and served by the source.
pub fn choices(
    source: DataSource,
    symbol: &str,
    timeframe: Option<Timeframe>,
    price_based: bool,
) -> Result<Vec<Timeframe>, Unavailable> {
    if price_based {
        return Err(Unavailable::PriceBased);
    }
    let timeframe = timeframe.ok_or(Unavailable::NoShorterTimeframe)?;
    let shorter: Vec<Timeframe> = Timeframe::PRESETS
        .into_iter()
        .rev()
        .filter(|lower| magnifier_problem(timeframe, *lower).is_none())
        .collect();
    if shorter.is_empty() {
        return Err(Unavailable::NoShorterTimeframe);
    }
    if source == DataSource::Formula || source.restates_history(symbol) {
        return Err(Unavailable::Source);
    }
    let market = VenueSymbol::new(source, symbol);
    let served: Vec<Timeframe> = shorter
        .into_iter()
        .filter(|lower| market.clone().for_timeframe(*lower).plan(*lower).is_some())
        .collect();
    if served.is_empty() {
        return Err(Unavailable::Source);
    }
    Ok(served)
}

/// The timeframe `magnifier` runs on among `choices` (longest first): the one chosen, while it
/// refines the chart; with none chosen the longest that does. `None` while it is off, or the one
/// chosen does not refine this chart.
pub fn resolve(magnifier: &BarMagnifier, choices: &[Timeframe]) -> Option<Timeframe> {
    if !magnifier.enabled {
        return None;
    }
    match magnifier.timeframe {
        // A timeframe chosen is run on, or on none: never quietly on another.
        Some(chosen) => choices.contains(&chosen).then_some(chosen),
        None => choices.first().copied(),
    }
}

/// What the report says about the magnifier of the run it is of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MagnifierNote {
    /// Orders filled along `timeframe` candles inside the newest `bars` of the bars; `capped` when
    /// the cap stopped the candles short of the oldest bar, `partial` when a request for older
    /// candles failed and those bars went without (a later run asks again).
    Used {
        timeframe: Timeframe,
        bars: usize,
        capped: bool,
        partial: bool,
    },
    /// The candles could not be had: the strategy ran without the magnifier.
    NotLoaded { timeframe: Timeframe },
    /// The chart offers no magnifier any more (another timeframe or chart type): the strategy ran
    /// without it.
    Unavailable(Unavailable),
    /// The timeframe chosen does not refine this chart's bars (it changed timeframe): the
    /// strategy ran without the magnifier rather than on another timeframe.
    Mismatch { timeframe: Timeframe },
}

impl MagnifierNote {
    /// Whether the candles were had as far as they were asked for: otherwise a later run asks
    /// for them again.
    pub(super) fn complete(self) -> bool {
        matches!(self, Self::Used { partial: false, .. })
    }
}

/// The magnifier a run asks for: of which market's bars, at which timeframe.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) source: DataSource,
    pub(super) symbol: String,
    pub(super) timeframe: Timeframe,
    pub(super) lower: Timeframe,
}

/// A magnifier loaded over some bars, with what the report says of it.
#[derive(Clone)]
pub(super) struct Loaded {
    pub(super) magnifier: Arc<Magnifier>,
    pub(super) note: MagnifierNote,
    /// The span the candles were asked over: from the oldest window's start up to the end of the
    /// newest closed candle asked for (exclusive).
    from: i64,
    to: i64,
    /// The provider said it has nothing older than `from`.
    begun: bool,
}

/// What a loaded magnifier lacks for a chart's bars as they are now.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Lack {
    /// It covers them as far as it can.
    Nothing,
    /// Bars that have closed came after the newest candle it asked for: only those are fetched,
    /// and carried on. A bar still open is no reason: it runs unmagnified past the candles in
    /// until a run starts after it has closed, so a run started on a live chart does not wait.
    Newer,
    /// Older bars were paged in that it could still hold: it is loaded again.
    Older,
}

impl Loaded {
    /// What this magnifier, loaded in full for an earlier run, lacks for `bars` of `timeframe` at
    /// `now`. One that came in partly or not at all is not carried on: it is loaded again after
    /// [`super::MAGNIFIER_RETRY`].
    pub(super) fn lack(&self, bars: &[Kline], timeframe: Timeframe, now: i64) -> Lack {
        let MagnifierNote::Used {
            capped,
            partial: false,
            ..
        } = self.note
        else {
            return Lack::Nothing;
        };
        let Some(first) = bars.first() else {
            return Lack::Nothing;
        };
        let length = timeframe.nominal_ms();
        let closed = bars.partition_point(|bar| bar.open_time + length <= now);
        if first.open_time < self.from && !self.begun && !capped {
            Lack::Older
        } else if closed > 0 && bars[closed - 1].open_time + length > self.to {
            Lack::Newer
        } else {
            Lack::Nothing
        }
    }
}

/// The magnifier of `bars` from `floor` on that have closed at `now`, of the candles that have. A
/// candle still open is no step of the path, and a bar still open keeps moving past the high and
/// low its candles in would be held to: it runs unmagnified, and is fetched again whole once a run
/// starts after it has closed ([`Lack::Newer`]).
fn magnify(
    bars: &[Kline],
    plan: &Plan,
    floor: i64,
    candles: &[Kline],
    proxy: bool,
    now: i64,
) -> Magnifier {
    let step = plan.lower.nominal_ms().max(1);
    let length = plan.timeframe.nominal_ms().max(1);
    let closed = candles.partition_point(|candle| candle.open_time + step <= now);
    let from_bar = bars.partition_point(|bar| bar.open_time < floor);
    let shut = bars
        .partition_point(|bar| bar.open_time + length <= now)
        .max(from_bar);
    Magnifier::new(&bars[from_bar..shut], step, &candles[..closed], proxy)
}

/// The most windows' worth of candles a load asks for, in caps: a market closed most of the day
/// (or with holes in its history) still fills its cap, and one with nothing to give is not asked
/// forever.
const WINDOWS_PER_CAP: usize = 4;

/// The candles of `plan` being fetched over some bars, newest page first, each page its own
/// request on the market's lane so the market's other requests are not held up behind them.
/// Dropped, it stops at the page in hand: a page not yet started returns at once.
pub(super) struct Fetching {
    plan: Plan,
    fetch: RangeFetch,
    bars: Arc<Vec<Kline>>,
    notify: Option<Notify>,
    cancelled: Arc<AtomicBool>,
    /// The market asked: the plan's, or the spot pair standing in for a perpetual.
    symbol: String,
    proxy: bool,
    page: usize,
    cap: usize,
    /// The magnifier carried on, when only the bars after it are fetched: its bars from the
    /// one at `floor` on are replaced. A failure leaves it as it was.
    previous: Option<Loaded>,
    /// The pages in, newest first.
    pages: Vec<Vec<Kline>>,
    /// The candles in.
    held: usize,
    /// The candles the windows asked for so far could hold, bounded by [`WINDOWS_PER_CAP`] caps.
    spent: usize,
    /// A page failed after others came in: the older bars go without.
    partial: bool,
    /// The provider said it has nothing older.
    begun: bool,
    /// Where the newest window ends (exclusive): the end of the newest bar.
    top: i64,
    /// Where the next page ends (exclusive), and where fetching stops: the oldest bar's open, or
    /// when carrying a magnifier on, the open of the bar its candles reached into.
    end: i64,
    floor: i64,
    stage: Stage,
}

enum Stage {
    Page(Pending<Answer>),
    Build(Pending<Loaded>),
    Done,
}

/// What one page's request came to.
enum Answer {
    Candles(Vec<Kline>),
    /// The provider said it has nothing older: the market's history begins here.
    HistoryBegins,
    Failed,
}

impl Drop for Fetching {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Fetching {
    /// Starts fetching `plan`'s candles inside `bars`, the newest [`CHART_MAGNIFIER_BARS`] at
    /// most.
    pub(super) fn start(
        fetch: RangeFetch,
        plan: &Plan,
        bars: Arc<Vec<Kline>>,
        notify: Option<Notify>,
    ) -> Self {
        Self::paged(
            fetch,
            plan,
            bars,
            notify,
            None,
            PAGE_CANDLES,
            CHART_MAGNIFIER_BARS,
        )
    }

    /// Carries `previous` on over the bars of `bars` that came after the newest candle it asked
    /// for: only those are fetched (from the open of the bar it reached into, which is fetched
    /// again whole), and the oldest bars are let go past [`CHART_MAGNIFIER_BARS`].
    pub(super) fn newer(
        fetch: RangeFetch,
        plan: &Plan,
        bars: Arc<Vec<Kline>>,
        previous: Loaded,
        notify: Option<Notify>,
    ) -> Self {
        Self::paged(
            fetch,
            plan,
            bars,
            notify,
            Some(previous),
            PAGE_CANDLES,
            CHART_MAGNIFIER_BARS,
        )
    }

    fn paged(
        fetch: RangeFetch,
        plan: &Plan,
        bars: Arc<Vec<Kline>>,
        notify: Option<Notify>,
        previous: Option<Loaded>,
        page: usize,
        cap: usize,
    ) -> Self {
        let spot = spot_proxy(plan.source, &plan.symbol, plan.lower);
        let top = bars
            .last()
            .map_or(0, |last| last.open_time + plan.timeframe.nominal_ms());
        let first = bars.first().map_or(top, |first| first.open_time);
        let floor = match &previous {
            // The bar the candles asked for reached into, fetched again whole.
            Some(previous) => {
                let reached = bars.partition_point(|bar| bar.open_time <= previous.to);
                bars.get(reached.saturating_sub(1))
                    .map_or(first, |bar| bar.open_time)
                    .max(first)
            }
            None => first,
        };
        let mut fetching = Self {
            plan: plan.clone(),
            fetch,
            bars,
            notify,
            cancelled: Arc::new(AtomicBool::new(false)),
            proxy: spot.is_some(),
            symbol: spot.unwrap_or_else(|| plan.symbol.clone()),
            page: page.max(1),
            cap,
            previous,
            pages: Vec::new(),
            held: 0,
            spent: 0,
            partial: false,
            begun: false,
            top,
            end: top,
            floor,
            stage: Stage::Done,
        };
        fetching.stage = fetching.next_page();
        fetching
    }

    /// The request for the page that ends at `end`, or the build once there is nothing older to
    /// ask for, the cap is held, or the windows' bound is reached.
    fn next_page(&mut self) -> Stage {
        let budget = self.cap.saturating_mul(WINDOWS_PER_CAP);
        let wanted = self
            .page
            .min(self.cap.saturating_sub(self.held))
            .min(budget.saturating_sub(self.spent));
        if self.end <= self.floor || wanted == 0 {
            return self.build();
        }
        let step = self.plan.lower.nominal_ms().max(1);
        let start = (self.end - step * wanted as i64).max(self.floor);
        let (fetch, cancelled) = (Arc::clone(&self.fetch), Arc::clone(&self.cancelled));
        let (source, symbol, lower, end) = (
            self.plan.source,
            self.symbol.clone(),
            self.plan.lower,
            self.end,
        );
        self.end = start;
        self.spent += wanted;
        Stage::Page(work_queue::start_for_market(
            self.plan.source,
            &self.plan.symbol,
            self.notify.clone(),
            move || {
                if cancelled.load(Ordering::Relaxed) {
                    return Answer::Failed;
                }
                match fetch(source, &symbol, lower, start, end, wanted) {
                    Ok(candles) => Answer::Candles(candles),
                    Err(error) if matches!(error.kind, ErrorKind::NoOlderData) => {
                        Answer::HistoryBegins
                    }
                    Err(_) => Answer::Failed,
                }
            },
        ))
    }

    /// Sorts the candles in into the bars, away from the frame loop.
    fn build(&mut self) -> Stage {
        let mut candles: Vec<Kline> = self.pages.drain(..).rev().flatten().collect();
        candles.dedup_by_key(|candle| candle.open_time);
        let (plan, bars, proxy, partial, begun, previous) = (
            self.plan.clone(),
            Arc::clone(&self.bars),
            self.proxy,
            self.partial,
            self.begun,
            self.previous.take(),
        );
        let (floor, top, cap) = (self.floor, self.top, self.cap);
        // Fetching stopped short of the oldest bar for the cap or the windows' bound.
        let short = !partial && !begun && self.end > self.floor;
        let from = self.end;
        Stage::Build(work_queue::start_for_market(
            self.plan.source,
            &self.plan.symbol,
            self.notify.clone(),
            move || {
                let step = plan.lower.nominal_ms().max(1);
                let now = now_ms();
                let to = top.min(now - now.rem_euclid(step));
                let built = magnify(&bars, &plan, floor, &candles, proxy, now);
                match previous {
                    // The cap or the windows' bound stopped the newer bars short of the candles
                    // in: carried on, they would leave bars between unmagnified unsaid. The
                    // newest are kept alone, said to be capped.
                    Some(_) if short && built.candles() > 0 => Loaded {
                        note: MagnifierNote::Used {
                            timeframe: plan.lower,
                            bars: built.bars_covered(),
                            capped: true,
                            partial: false,
                        },
                        magnifier: Arc::new(built),
                        from,
                        to,
                        begun: false,
                    },
                    Some(previous) => {
                        let MagnifierNote::Used { capped, .. } = previous.note else {
                            return previous;
                        };
                        let (magnifier, trimmed) = previous.magnifier.extended(floor, &built, cap);
                        let from = if trimmed {
                            magnifier.first_open().unwrap_or(previous.from)
                        } else {
                            previous.from
                        };
                        Loaded {
                            note: MagnifierNote::Used {
                                timeframe: plan.lower,
                                bars: magnifier.bars_covered(),
                                capped: capped || trimmed,
                                partial: false,
                            },
                            magnifier: Arc::new(magnifier),
                            from,
                            to,
                            begun: previous.begun && !trimmed,
                        }
                    }
                    None if built.candles() == 0 => not_loaded(&plan),
                    None => Loaded {
                        note: MagnifierNote::Used {
                            timeframe: plan.lower,
                            bars: built.bars_covered(),
                            capped: short,
                            partial,
                        },
                        magnifier: Arc::new(built),
                        from,
                        to,
                        begun,
                    },
                }
            },
        ))
    }

    /// The magnifier, the one time it is in; `None` while pages are still coming.
    pub(super) fn poll(&mut self) -> Option<Loaded> {
        loop {
            match &mut self.stage {
                Stage::Page(pending) => {
                    let answer = pending.poll_or(|| Answer::Failed)?;
                    match answer {
                        Answer::Candles(page) => {
                            // A window with nothing in it may be a gap in the market's history
                            // (or a closed session): the windows go on to the oldest bar, the
                            // cap, or the windows' bound.
                            self.held += page.len();
                            self.pages.push(page);
                            self.stage = self.next_page();
                        }
                        Answer::HistoryBegins => {
                            self.begun = true;
                            self.stage = self.build();
                        }
                        // A magnifier carried on is left as it was: the newer bars go without
                        // until a later run asks again.
                        Answer::Failed if self.previous.is_some() => {
                            self.stage = Stage::Done;
                            return self.previous.take();
                        }
                        // A page that failed after others came in leaves those to use, said to
                        // be partial.
                        Answer::Failed if self.held > 0 => {
                            self.partial = true;
                            self.stage = self.build();
                        }
                        Answer::Failed => {
                            self.stage = Stage::Done;
                            return Some(not_loaded(&self.plan));
                        }
                    }
                }
                Stage::Build(pending) => {
                    let plan = self.plan.clone();
                    let loaded = pending.poll_or(|| not_loaded(&plan))?;
                    self.stage = Stage::Done;
                    return Some(loaded);
                }
                Stage::Done => return None,
            }
        }
    }
}

fn not_loaded(plan: &Plan) -> Loaded {
    Loaded {
        magnifier: Arc::default(),
        note: MagnifierNote::NotLoaded {
            timeframe: plan.lower,
        },
        from: 0,
        to: 0,
        begun: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_are_shorter_timeframes_that_divide_the_bar_longest_first() {
        let choices = choices(
            DataSource::Binance,
            "BTCUSDT",
            Some(Timeframe::MINUTE_10),
            false,
        )
        .expect("Binance has minutes");
        assert_eq!(choices.first(), Some(&Timeframe::MINUTE_5));
        assert!(choices.contains(&Timeframe::MINUTE_2));
        assert!(choices.contains(&Timeframe::MINUTE_1));
        assert!(!choices.contains(&Timeframe::MINUTE_10));
        for uneven in [Timeframe::MINUTE_3, Timeframe::SECOND_45] {
            assert!(
                !choices.contains(&uneven),
                "only timeframes that divide the bar"
            );
        }
        for pair in choices.windows(2) {
            assert!(pair[0].nominal_ms() > pair[1].nominal_ms());
        }
    }

    #[test]
    fn a_chart_with_nothing_shorter_or_of_price_built_bars_has_no_magnifier() {
        assert_eq!(
            choices(
                DataSource::Binance,
                "BTCUSDT",
                Some(Timeframe::HOUR_1),
                true
            ),
            Err(Unavailable::PriceBased)
        );
        assert_eq!(
            choices(DataSource::Binance, "BTCUSDT", None, false),
            Err(Unavailable::NoShorterTimeframe)
        );
        assert_eq!(
            choices(
                DataSource::Binance,
                "BTCUSDT",
                Some(Timeframe::SECOND_1),
                false
            ),
            Err(Unavailable::NoShorterTimeframe)
        );
    }

    #[test]
    fn the_magnifier_runs_on_the_choice_or_on_none_and_unchosen_on_the_longest() {
        let choices = [Timeframe::MINUTE_5, Timeframe::MINUTE_1];
        let mut magnifier = BarMagnifier::default();
        assert_eq!(resolve(&magnifier, &choices), None, "off");
        magnifier.enabled = true;
        assert_eq!(resolve(&magnifier, &choices), Some(Timeframe::MINUTE_5));
        magnifier.timeframe = Some(Timeframe::MINUTE_1);
        assert_eq!(resolve(&magnifier, &choices), Some(Timeframe::MINUTE_1));
        magnifier.timeframe = Some(Timeframe::MINUTE_15);
        assert_eq!(
            resolve(&magnifier, &choices),
            None,
            "never on another than chosen"
        );
        assert_eq!(resolve(&magnifier, &[]), None);
    }

    fn hours(count: i64) -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                open_time: index * 3_600_000,
                close_time: (index + 1) * 3_600_000 - 1,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 1.0,
            })
            .collect()
    }

    /// A market whose candles span each hour's whole range, counting the requests made of it.
    fn market(calls: &Arc<std::sync::atomic::AtomicUsize>) -> RangeFetch {
        let calls = Arc::clone(calls);
        Arc::new(move |_, _, timeframe, start, end, max| {
            calls.fetch_add(1, Ordering::SeqCst);
            let step = timeframe.nominal_ms();
            let all: Vec<Kline> = (0..)
                .map(|index| start + index * step)
                .take_while(|open| *open < end)
                .map(|open| Kline {
                    open_time: open,
                    close_time: open + step - 1,
                    open: 100.0,
                    high: 101.0,
                    low: 99.0,
                    close: 100.5,
                    volume: 1.0,
                })
                .collect();
            Ok(all[all.len().saturating_sub(max)..].to_vec())
        })
    }

    fn plan() -> Plan {
        Plan {
            source: DataSource::Binance,
            symbol: "BTCUSDT".into(),
            timeframe: Timeframe::HOUR_1,
            lower: Timeframe::MINUTE_5,
        }
    }

    fn paged(
        fetch: RangeFetch,
        plan: &Plan,
        bars: Arc<Vec<Kline>>,
        notify: Option<Notify>,
        page: usize,
        cap: usize,
    ) -> Fetching {
        Fetching::paged(fetch, plan, bars, notify, None, page, cap)
    }

    fn finish(mut fetching: Fetching) -> Loaded {
        let mut found = None;
        work_queue::wait_until("the magnifier never loaded", || {
            found = found.take().or_else(|| fetching.poll());
            found.is_some()
        });
        found.expect("loaded")
    }

    #[test]
    fn a_load_comes_page_by_page_and_says_what_it_covers_and_whether_the_cap_cut_it() {
        use std::sync::atomic::AtomicUsize;
        let calls = Arc::new(AtomicUsize::new(0));
        let bars = Arc::new(hours(4));
        let whole = finish(paged(
            market(&calls),
            &plan(),
            Arc::clone(&bars),
            None,
            10,
            1_000,
        ));
        assert_eq!(
            whole.note,
            MagnifierNote::Used {
                timeframe: Timeframe::MINUTE_5,
                bars: 4,
                capped: false,
                partial: false,
            }
        );
        assert_eq!(whole.magnifier.candles(), 48);
        assert_eq!(calls.load(Ordering::SeqCst), 5, "48 candles in pages of 10");

        let capped = finish(paged(market(&calls), &plan(), bars, None, 10, 20));
        let MagnifierNote::Used { bars, capped, .. } = capped.note else {
            panic!("some candles came in: {:?}", capped.note);
        };
        assert!(
            capped && bars < 4,
            "the newest bars only, said to be capped"
        );
    }

    #[test]
    fn a_market_with_no_candles_loads_nothing_and_a_dropped_load_asks_no_more() {
        use std::sync::atomic::AtomicUsize;
        let empty: RangeFetch = Arc::new(|_, _, _, _, _, _| Ok(Vec::new()));
        assert_eq!(
            finish(Fetching::start(empty, &plan(), Arc::new(hours(4)), None)).note,
            MagnifierNote::NotLoaded {
                timeframe: Timeframe::MINUTE_5
            }
        );

        let calls = Arc::new(AtomicUsize::new(0));
        let fetching = paged(
            market(&calls),
            &plan(),
            Arc::new(hours(400)),
            None,
            10,
            1_000_000,
        );
        drop(fetching);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            calls.load(Ordering::SeqCst) <= 1,
            "no page after the one in hand"
        );
    }

    #[test]
    fn a_gap_in_the_history_is_passed_over_and_a_failed_page_leaves_a_partial_magnifier() {
        use std::sync::atomic::AtomicUsize;
        let calls = Arc::new(AtomicUsize::new(0));
        let whole = market(&calls);
        // The market has no candles in the third and fourth hours: a window of them comes back
        // empty, and older ones are still asked for.
        let gapped: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
            let candles = whole(source, symbol, timeframe, start, end, max)?;
            Ok(candles
                .into_iter()
                .filter(|candle| !(2 * 3_600_000..4 * 3_600_000).contains(&candle.open_time))
                .collect())
        });
        let loaded = finish(paged(gapped, &plan(), Arc::new(hours(6)), None, 12, 1_000));
        assert_eq!(
            loaded.magnifier.candles(),
            48,
            "the hours on both sides of the gap"
        );
        assert!(matches!(
            loaded.note,
            MagnifierNote::Used {
                capped: false,
                partial: false,
                ..
            }
        ));
        assert!(loaded.note.complete());

        // The provider saying it has nothing older ends the load where it is, in full.
        let inner = market(&calls);
        let begins: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
            if start < 2 * 3_600_000 {
                return Err(degenview_market::error::ProviderError::new(
                    source,
                    ErrorKind::NoOlderData,
                ));
            }
            inner(source, symbol, timeframe, start, end, max)
        });
        let begun = finish(paged(begins, &plan(), Arc::new(hours(4)), None, 12, 1_000));
        assert_eq!(begun.magnifier.candles(), 24);
        assert!(begun.note.complete());
        assert!(
            matches!(begun.note, MagnifierNote::Used { capped: false, .. }),
            "where the history begins is no cap"
        );

        // The second page fails: the newest hour's candles are used, said to be partial.
        let pages = Arc::new(AtomicUsize::new(0));
        let inner = market(&calls);
        let failing: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
            if pages.fetch_add(1, Ordering::SeqCst) == 1 {
                return Err(degenview_market::error::ProviderError::new(
                    source,
                    ErrorKind::Refused(None),
                ));
            }
            inner(source, symbol, timeframe, start, end, max)
        });
        let partial = finish(paged(failing, &plan(), Arc::new(hours(4)), None, 12, 1_000));
        assert_eq!(
            partial.note,
            MagnifierNote::Used {
                timeframe: Timeframe::MINUTE_5,
                bars: 1,
                capped: false,
                partial: true,
            }
        );
        assert!(!partial.note.complete(), "a later run asks again");
    }

    #[test]
    fn a_market_closed_half_the_time_still_fills_the_cap() {
        use std::sync::atomic::AtomicUsize;
        let calls = Arc::new(AtomicUsize::new(0));
        let whole = market(&calls);
        // Trading only in even hours, as a market with sessions.
        let sessions: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
            let candles = whole(source, symbol, timeframe, start, end, max)?;
            Ok(candles
                .into_iter()
                .filter(|candle| (candle.open_time / 3_600_000) % 2 == 0)
                .collect())
        });
        let loaded = finish(paged(sessions, &plan(), Arc::new(hours(40)), None, 12, 60));
        assert_eq!(loaded.magnifier.candles(), 60, "the cap's worth of candles");
        assert!(matches!(
            loaded.note,
            MagnifierNote::Used {
                bars: 5,
                capped: true,
                ..
            }
        ));

        // A market with nothing to give is asked a bounded number of windows.
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        let nothing: RangeFetch = Arc::new(move |_, _, _, _, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        });
        let none = finish(paged(nothing, &plan(), Arc::new(hours(400)), None, 12, 60));
        assert!(!none.note.complete());
        assert_eq!(
            asked.load(Ordering::SeqCst),
            WINDOWS_PER_CAP * 60 / 12,
            "the windows' bound"
        );
    }

    #[test]
    fn a_bar_still_open_is_left_unmagnified() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let bars = hours(5);
        let candles = market(&calls)(
            DataSource::Binance,
            "BTCUSDT",
            Timeframe::MINUTE_5,
            0,
            5 * 3_600_000,
            usize::MAX,
        )
        .expect("candles");
        // Half an hour into the bar at 4h: its first candles have closed, the bar has not.
        let now = 4 * 3_600_000 + 30 * 60_000;
        for proxy in [false, true] {
            let built = magnify(&bars, &plan(), 0, &candles, proxy, now);
            assert_eq!(built.bars_covered(), 4, "proxy {proxy}");
            assert!(built.within(4 * 3_600_000).is_empty(), "proxy {proxy}");
            assert_eq!(built.within(3 * 3_600_000).len(), 12, "proxy {proxy}");
        }
        let later = magnify(&bars, &plan(), 0, &candles, false, 5 * 3_600_000);
        assert_eq!(later.bars_covered(), 5, "closed, it is magnified");
    }

    #[test]
    fn bars_that_come_later_are_fetched_alone_and_carried_on_within_the_cap() {
        use std::sync::atomic::AtomicUsize;
        let calls = Arc::new(AtomicUsize::new(0));
        let first = finish(paged(
            market(&calls),
            &plan(),
            Arc::new(hours(4)),
            None,
            12,
            1_000,
        ));
        assert_eq!(
            first.lack(&hours(4), Timeframe::HOUR_1, i64::MAX),
            Lack::Nothing
        );
        let grown = Arc::new(hours(6));
        assert_eq!(first.lack(&grown, Timeframe::HOUR_1, i64::MAX), Lack::Newer);
        // Only an open bar past the candles: no reason to fetch, nor to make a run wait.
        assert_eq!(
            first.lack(&hours(5), Timeframe::HOUR_1, 4 * 3_600_000 + 1),
            Lack::Nothing
        );
        assert_eq!(
            first.lack(&grown, Timeframe::HOUR_1, 5 * 3_600_000),
            Lack::Newer,
            "the bar at 4h has closed"
        );

        let windows = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&windows);
        let inner = market(&calls);
        let watched: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
            seen.lock().expect("windows").push(start);
            inner(source, symbol, timeframe, start, end, max)
        });
        let carried = |cap| {
            let mut fetching = Fetching::paged(
                Arc::clone(&watched),
                &plan(),
                Arc::clone(&grown),
                None,
                Some(first.clone()),
                12,
                cap,
            );
            let mut found = None;
            work_queue::wait_until("the newer bars never loaded", || {
                found = found.take().or_else(|| fetching.poll());
                found.is_some()
            });
            found.expect("loaded")
        };
        let whole = carried(1_000);
        assert!(
            windows
                .lock()
                .expect("windows")
                .iter()
                .all(|start| *start >= 4 * 3_600_000),
            "only the newer bars are asked for"
        );
        assert_eq!(whole.magnifier.candles(), 72);
        assert_eq!(
            whole.note,
            MagnifierNote::Used {
                timeframe: Timeframe::MINUTE_5,
                bars: 6,
                capped: false,
                partial: false,
            }
        );
        assert_eq!(
            whole.lack(&grown, Timeframe::HOUR_1, i64::MAX),
            Lack::Nothing
        );

        let newest = carried(60);
        assert!(matches!(
            newest.note,
            MagnifierNote::Used {
                bars: 5,
                capped: true,
                ..
            }
        ));

        // A cap the newer bars alone reach keeps only them, said to be capped: no hole between.
        let alone = carried(12);
        assert_eq!(
            alone.note,
            MagnifierNote::Used {
                timeframe: Timeframe::MINUTE_5,
                bars: 1,
                capped: true,
                partial: false,
            }
        );
        assert_eq!(alone.magnifier.first_open(), Some(5 * 3_600_000));

        // Older bars paged in are loaded again, while the cap has room.
        let later = Arc::new(hours(6)[2..].to_vec());
        let loaded = finish(paged(market(&calls), &plan(), later, None, 12, 1_000));
        assert_eq!(
            loaded.lack(&hours(6), Timeframe::HOUR_1, i64::MAX),
            Lack::Older
        );
    }
}
