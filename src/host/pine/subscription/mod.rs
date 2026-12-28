//! Runs each distinct armed Pine snapshot on its own market series and routes its realtime signals.
//! Chart information is used only to verify legacy rows before migration.

use super::KlineSecurityDataProvider;
use super::alert_market::{AlertMarket, MarketKey, MarketSnapshot};
use super::security_cache::SeriesHold;
use crate::host::mql::alert::MqlAlertRun;
use crate::model::alert::pine::{
    ChartKey, PineAlertFrequency, PineAlertSelector, PineAlertSnapshot, PineAlertSubscription,
    ScriptFailure,
};
use crate::model::chart::{session_choice, synthetic};
use crate::model::pine::instance::{PineInstance, StoredInput};
use crate::store::Store;
use degenview_market::error::ProviderError;
use degenview_market_core::Timeframe;
use degenview_pine::Diagnostic;
use degenview_pine::builtins::alert::frequency::AlertFrequency;
use degenview_pine::compiler::program::SymbolInfo;
use degenview_pine::runtime::execution::ExecutionController;
use degenview_pine::runtime::state::AlertEvent;
use degenview_pine::syntax::token::Limits;
use degenview_pine::time::bucket::seconds_of;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// The saved context visible on one chart, used to identify a previously running legacy alert.
pub struct ChartFeed {
    pub on: ChartKey,
    pub symbol_key: String,
    pub timeframe: String,
    pub construction: Option<synthetic::Construction>,
    pub instances: Vec<PineInstance>,
}

/// Legacy active rows may be migrated automatically when exactly one chart proves the original
/// attachment. A still-open original tab takes precedence over a reopened layout in another tab.
pub fn confirmed_legacy(subscriptions: &[PineAlertSubscription], charts: &[ChartFeed]) -> Vec<u64> {
    let candidates: Vec<_> = subscriptions
        .iter()
        .filter_map(|row| legacy_origin(row, charts).map(|chart| (row, chart.on)))
        .collect();
    candidates
        .iter()
        .filter(|(row, chart)| {
            !candidates.iter().any(|(other, other_chart)| {
                row.id != other.id && chart == other_chart && row.instance_id == other.instance_id
            })
        })
        .map(|(row, _)| row.id)
        .collect()
}

/// The verified chart supplying the construction when an old alert is frozen as a snapshot.
pub fn legacy_origin<'a>(
    row: &PineAlertSubscription,
    charts: &'a [ChartFeed],
) -> Option<&'a ChartFeed> {
    if row.snapshot.is_some()
        || !row.is_active()
        || row.source.is_empty()
        || crate::store::scripts::hash_source(&row.source) != row.source_hash
    {
        return None;
    }
    let original_tab_is_open = charts
        .iter()
        .any(|chart| Some(chart.on.workspace_id) == row.workspace_id);
    let mut matching = charts.iter().filter(|chart| {
        chart.on.chart_id == row.chart_id
            && (!original_tab_is_open || Some(chart.on.workspace_id) == row.workspace_id)
            && row.watches(&chart.symbol_key, &chart.timeframe)
            && chart.instances.iter().any(|instance| {
                Some(instance.id) == row.instance_id
                    && instance.source.as_ref() == row.source
                    && instance.inputs == row.inputs
            })
    });
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PineAlertDataStatus {
    Loading,
    Ready,
    Stale(ProviderError),
    Unavailable(Option<ProviderError>),
}

#[derive(Clone)]
struct Status {
    data: PineAlertDataStatus,
    failure: Option<ScriptFailure>,
}

/// Delivery options and the selected signal do not affect what the script computes.
struct RunKey {
    market: MarketKey,
    source: String,
    language: crate::model::pine::script::ScriptLanguage,
    inputs: HashMap<String, StoredInput>,
    construction: Option<synthetic::Construction>,
    libraries: BTreeMap<String, String>,
    /// How late the market's bars arrive. A run fixes it when built, and it can change: an
    /// Alpaca plan is found out after the app starts.
    delay: Option<Duration>,
}

impl RunKey {
    fn new(market: MarketKey, row: &PineAlertSubscription, snapshot: &PineAlertSnapshot) -> Self {
        let delay = Self::delay_of(&market);
        Self {
            market,
            delay,
            source: row.source.clone(),
            language: snapshot.language,
            inputs: row.inputs.clone(),
            construction: snapshot.construction,
            libraries: snapshot.libraries.clone(),
        }
    }

    fn matches(
        &self,
        market: &MarketKey,
        row: &PineAlertSubscription,
        snapshot: &PineAlertSnapshot,
    ) -> bool {
        self.market == *market
            && self.source == row.source
            && self.language == snapshot.language
            && self.inputs == row.inputs
            && self.construction == snapshot.construction
            && self.libraries == snapshot.libraries
            && self.delay == Self::delay_of(market)
    }

    fn delay_of(market: &MarketKey) -> Option<Duration> {
        let market = &market.market;
        market
            .source()
            .bars_delay(market.as_str(), market.session())
    }

    fn symbol(&self) -> SymbolInfo {
        let market = &self.market.market;
        let mut symbol = SymbolInfo::of_market(market.source(), market.as_str(), market.session());
        symbol.ticker_id = session_choice::encode(&symbol.ticker_id, market.session());
        if let Some(construction) = self.construction {
            symbol.chart = construction.chart_type().kind();
        }
        symbol
    }
}

struct Running {
    key: RunKey,
    /// Indices in the host's current subscriptions. Rebuilt on a store revision.
    members: Vec<usize>,
    /// A compile error, or the runtime error of a run that panicked. A failed run stays failed,
    /// and emits nothing, until a different execution configuration, a pause or a hand-off
    /// replaces it: a run that panicked is not retried on every pass.
    controller: Option<Result<ExecutionController, ScriptFailure>>,
    /// MQL5 alert runs keep their interpreter and indicators state here instead.
    mql: Option<Result<MqlAlertRun, ScriptFailure>>,
    /// Holds requested series across a replay and detects corrections to those series.
    series: SeriesHold,
    /// The restatement and feed revision of the bars last run.
    restated: Option<(u64, u64)>,
}

impl Running {
    fn new(key: RunKey, row: &PineAlertSubscription, snapshot: &PineAlertSnapshot) -> Self {
        let series = SeriesHold::default();
        let timeframe = key.market.timeframe;
        let mut controller = None;
        let mut mql = None;
        if snapshot.language == crate::model::pine::script::ScriptLanguage::Mql5 {
            let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                MqlAlertRun::new(
                    &key.source,
                    &key.libraries,
                    row.input_values(),
                    key.symbol(),
                    timeframe,
                )
            }));
            mql = Some(match compiled {
                Ok(result) => result,
                Err(_) => Err(crashed(row)),
            });
        } else {
            let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ExecutionController::new(
                    &key.source,
                    row.input_values(),
                    key.symbol(),
                    None,
                    Limits::default(),
                    snapshot,
                    Some(Box::new(KlineSecurityDataProvider::for_alert(
                        series.clone(),
                    ))),
                    None,
                )
            }));
            controller = Some(match compiled {
                Ok(Ok(controller)) => {
                    let controller = controller.with_alert_mode().with_timeframe(timeframe);
                    Ok(if key.construction.is_some() {
                        controller.with_bar_seconds(seconds_of(timeframe))
                    } else {
                        controller.with_settle_delay(key.market.market.source().settle_delay_ms())
                    })
                }
                Ok(Err(error)) => Err(ScriptFailure::Compile(error)),
                Err(_) => Err(crashed(row)),
            });
        }
        Self {
            key,
            members: Vec::new(),
            controller,
            mql,
            series,
            restated: None,
        }
    }

    fn failure(&self) -> Option<ScriptFailure> {
        if let Some(mql) = &self.mql {
            return match mql {
                Err(failure) => Some(failure.clone()),
                Ok(run) => run.failure(),
            };
        }
        match self.controller.as_ref()? {
            Err(failure) => Some(failure.clone()),
            Ok(controller) => controller.error().cloned().map(ScriptFailure::Runtime),
        }
    }

    /// [`Self::advance`], with a panic in the interpreter or a data provider contained to this
    /// run: the controller, left mid-update, is dropped for a failure the Alerts window shows.
    fn advance_contained(
        &mut self,
        market: Option<&MarketSnapshot>,
        now_ms: i64,
        row: &PineAlertSubscription,
    ) -> (PineAlertDataStatus, Vec<AlertEvent>) {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.advance(market, now_ms)
        })) {
            Ok(outcome) => outcome,
            Err(_) => {
                if self.mql.is_some() {
                    self.mql = Some(Err(crashed(row)));
                } else {
                    self.controller = Some(Err(crashed(row)));
                }
                let data = market.map_or(PineAlertDataStatus::Loading, |market| {
                    market
                        .error
                        .clone()
                        .map_or(PineAlertDataStatus::Ready, PineAlertDataStatus::Stale)
                });
                (data, Vec::new())
            }
        }
    }

    /// Runs the script on what the market holds now. Bars stay worth running while a request
    /// fails: they are only older. Bars that may be missing candles (a broken stream not yet
    /// repaired) are not run at all; once repaired the controller tells a continuation from
    /// another history by the bars themselves, and catches up what closed meanwhile.
    fn advance(
        &mut self,
        market: Option<&MarketSnapshot>,
        now_ms: i64,
    ) -> (PineAlertDataStatus, Vec<AlertEvent>) {
        #[cfg(test)]
        tests::panic_if_marked(&self.key.source);
        let Some(market) = market else {
            return (PineAlertDataStatus::Loading, Vec::new());
        };
        if market.bars.is_empty() {
            let data = market
                .error
                .clone()
                .map_or(PineAlertDataStatus::Loading, |error| {
                    PineAlertDataStatus::Unavailable(Some(error))
                });
            return (data, Vec::new());
        }
        let data = market
            .error
            .clone()
            .map_or(PineAlertDataStatus::Ready, PineAlertDataStatus::Stale);
        if market.freshness.gap {
            return (data, Vec::new());
        }
        let read = Some((market.restated, market.feed));
        let replay = self.restated != read || (self.mql.is_none() && self.series.restated());
        self.restated = read;
        let constructed;
        let bars = if let Some(construction) = self.key.construction {
            constructed = synthetic::build_with(
                construction,
                &market.bars,
                self.key.symbol().market_time_ms(now_ms),
            )
            .klines();
            &constructed
        } else {
            &market.bars
        };
        let alerts = if let Some(mql) = &mut self.mql {
            match mql {
                Ok(run) => run.advance(bars, now_ms, market.freshness.as_of_ms, replay),
                Err(_) => Vec::new(),
            }
        } else {
            let Some(Ok(controller)) = self.controller.as_mut() else {
                return (data, Vec::new());
            };
            controller.update_alerts(bars, now_ms, market.freshness.as_of_ms, replay)
        };
        (data, alerts)
    }
}

pub struct PineSubscriptionHost {
    subscriptions: Vec<PineAlertSubscription>,
    market: AlertMarket,
    running: Vec<Running>,
    status: HashMap<u64, Status>,
    /// When each running alert last became active here (created, resumed, or first seen): it
    /// shares a run with others of the same execution, but a bar that closed before this time is
    /// not news to it, however late the run reports the close.
    active_since: HashMap<u64, i64>,
    changed: bool,
}

impl PineSubscriptionHost {
    pub fn load(store: &Store) -> Self {
        Self {
            subscriptions: store.pine_subscriptions(),
            market: AlertMarket::default(),
            running: Vec::new(),
            status: HashMap::new(),
            active_since: HashMap::new(),
            changed: true,
        }
    }

    pub fn reload(&mut self, store: &Store) {
        let Ok(subscriptions) = store.pine_subscriptions_strict() else {
            return;
        };
        if subscriptions == self.subscriptions {
            return;
        }
        self.status.retain(|id, _| {
            let before = self.subscriptions.iter().find(|row| row.id == *id);
            let after = subscriptions.iter().find(|row| row.id == *id);
            before.zip(after).is_some_and(|(before, after)| {
                after.is_active()
                    && before.symbol_key == after.symbol_key
                    && before.timeframe == after.timeframe
                    && before.source == after.source
                    && before.inputs == after.inputs
                    && before
                        .snapshot
                        .as_ref()
                        .zip(after.snapshot.as_ref())
                        .is_some_and(|(before, after)| {
                            before.language == after.language
                                && before.construction == after.construction
                                && before.libraries == after.libraries
                        })
            })
        });
        self.subscriptions = subscriptions;
        self.changed = true;
    }

    pub fn subscriptions(&self) -> &[PineAlertSubscription] {
        &self.subscriptions
    }

    /// Drops candle demand and interpreter state on a monitoring-owner handoff.
    pub fn suspend(&mut self) {
        self.market = AlertMarket::default();
        self.running.clear();
        self.status.clear();
        self.changed = true;
    }

    /// The UI can read this copy without sharing its lock with compilation, Pine evaluation or I/O.
    pub fn publish_status(&self, view: &mut Self) {
        view.status.clone_from(&self.status);
        if view.subscriptions != self.subscriptions {
            view.subscriptions.clone_from(&self.subscriptions);
            view.changed = true;
        }
    }

    pub fn failure(&self, subscription_id: u64) -> Option<ScriptFailure> {
        self.status.get(&subscription_id)?.failure.clone()
    }

    pub fn data_status(&self, subscription_id: u64) -> Option<PineAlertDataStatus> {
        Some(self.status.get(&subscription_id)?.data.clone())
    }

    /// How many scripts the last pass kept running: none once every alert is paused, expired or
    /// deleted, or after [`Self::suspend`].
    pub fn running_scripts(&self) -> usize {
        self.running.len()
    }

    pub fn run_active(&mut self, now_ms: i64) -> Vec<(PineAlertSubscription, AlertEvent)> {
        self.prepare(now_ms);
        let keys: HashSet<_> = self
            .running
            .iter()
            .map(|run| run.key.market.clone())
            .collect();
        self.market.sync(keys.iter().cloned(), Instant::now(), None);
        let datasets: HashMap<_, _> = keys
            .into_iter()
            .filter_map(|key| self.market.snapshot(&key).map(|data| (key, data)))
            .collect();
        self.evaluate(|key| datasets.get(key), now_ms)
    }

    fn prepare(&mut self, now_ms: i64) {
        let late_otherwise = self
            .running
            .iter()
            .any(|run| run.key.delay != RunKey::delay_of(&run.key.market));
        if std::mem::take(&mut self.changed) || late_otherwise {
            let mut old = std::mem::take(&mut self.running);
            // `reload` already dropped the status of rows whose run changed; the rest keep theirs
            // until their run reports again.
            for (index, row) in self.subscriptions.iter().enumerate() {
                let Some(snapshot) = row.snapshot.as_ref().filter(|s| is_due(row, s, now_ms))
                else {
                    continue;
                };
                self.active_since.entry(row.id).or_insert(now_ms);
                let market = Timeframe::parse(&row.timeframe)
                    .ok()
                    .and_then(|timeframe| MarketKey::new(&row.symbol_key, timeframe));
                let Some(market) = market else {
                    self.status.insert(
                        row.id,
                        Status {
                            data: PineAlertDataStatus::Unavailable(None),
                            failure: None,
                        },
                    );
                    continue;
                };
                let index_of = |run: &Running| run.key.matches(&market, row, snapshot);
                if let Some(run) = self.running.iter_mut().find(|run| index_of(run)) {
                    run.members.push(index);
                    continue;
                }
                let mut run = old
                    .iter()
                    .position(index_of)
                    .map(|old_index| old.swap_remove(old_index))
                    .unwrap_or_else(|| {
                        Running::new(RunKey::new(market, row, snapshot), row, snapshot)
                    });
                run.members.clear();
                run.members.push(index);
                self.running.push(run);
            }
        }
        let subscriptions = &self.subscriptions;
        self.running.retain_mut(|run| {
            run.members.retain(|index| {
                let row = &subscriptions[*index];
                row.snapshot
                    .as_ref()
                    .is_some_and(|snapshot| is_due(row, snapshot, now_ms))
            });
            !run.members.is_empty()
        });
        for row in subscriptions {
            if row
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| !is_due(row, snapshot, now_ms))
            {
                self.status.remove(&row.id);
            }
        }
        // An alert that is not running (paused, expired, deleted) starts over when it runs again.
        let running: HashSet<u64> = self
            .running
            .iter()
            .flat_map(|run| run.members.iter().map(|index| subscriptions[*index].id))
            .collect();
        self.active_since.retain(|id, _| running.contains(id));
    }

    fn evaluate<'a>(
        &mut self,
        mut dataset: impl FnMut(&MarketKey) -> Option<&'a MarketSnapshot>,
        now_ms: i64,
    ) -> Vec<(PineAlertSubscription, AlertEvent)> {
        let mut fired = Vec::new();
        for run in &mut self.running {
            let first = &self.subscriptions[run.members[0]];
            let (data, events) = run.advance_contained(dataset(&run.key.market), now_ms, first);
            let status = Status {
                data,
                failure: run.failure(),
            };
            for index in &run.members {
                let row = &self.subscriptions[*index];
                let snapshot = row.snapshot.as_ref().expect("only snapshots run");
                self.status.insert(row.id, status.clone());
                let since = run
                    .key
                    .symbol()
                    .market_time_ms(self.active_since.get(&row.id).copied().unwrap_or(i64::MIN));
                route(row, snapshot, since, &events, &mut fired);
            }
        }
        fired
    }

    #[cfg(test)]
    pub(crate) fn run_with_test_bars(
        &mut self,
        symbol_key: &str,
        timeframe: Timeframe,
        bars: &[degenview_market_core::Kline],
        now_ms: i64,
    ) -> Vec<(PineAlertSubscription, AlertEvent)> {
        let key = MarketKey::new(symbol_key, timeframe).expect("test market");
        let snapshot = MarketSnapshot {
            bars: std::sync::Arc::new(bars.to_vec()),
            restated: 0,
            feed: 0,
            error: None,
            freshness: Default::default(),
        };
        self.prepare(now_ms);
        self.evaluate(|candidate| (candidate == &key).then_some(&snapshot), now_ms)
    }
}

/// The failure of a run whose interpreter panicked, logged once, when it happens.
fn crashed(row: &PineAlertSubscription) -> ScriptFailure {
    eprintln!(
        "Pine alerts: the script of alert {} stopped unexpectedly; its run is suspended until its configuration changes",
        row.id
    );
    ScriptFailure::Runtime(Diagnostic::error(
        "PINE9999",
        degenview_pine::DiagnosticCategory::Runtime,
        "The script stopped unexpectedly.",
        degenview_pine::SourceRange::ZERO,
    ))
}

fn is_due(row: &PineAlertSubscription, snapshot: &PineAlertSnapshot, now_ms: i64) -> bool {
    row.is_active()
        && snapshot
            .expires_at_ms
            .is_none_or(|expires| now_ms < expires)
}

/// The store atomically claims any durable frequency limit before delivery. This pass only
/// coalesces matching conditions produced within the same execution update.
///
/// A bar's close is news only to an alert that was running when the bar closed (`since`, in the
/// feed's time): a run reports a close once it can be sure of it, which can be after another
/// alert of the same execution was created or resumed.
fn route(
    row: &PineAlertSubscription,
    snapshot: &PineAlertSnapshot,
    since: i64,
    events: &[AlertEvent],
    fired: &mut Vec<(PineAlertSubscription, AlertEvent)>,
) {
    let condition = matches!(snapshot.selector, PineAlertSelector::Condition(_));
    let user_frequency =
        condition || snapshot.language == crate::model::pine::script::ScriptLanguage::Mql5;
    let mut matched = false;
    let mut bar = None;
    for event in events
        .iter()
        .filter(|event| snapshot.selector.matches(event.kind, event.signal_site))
        .filter(|event| !event.is_confirmed || event.close_time >= since)
    {
        if user_frequency
            && !snapshot
                .frequency
                .accepts(event.is_confirmed, matched, bar == Some(event.time))
        {
            continue;
        }
        matched = true;
        bar = Some(event.time);
        let mut event = event.clone();
        if user_frequency {
            event.frequency = match snapshot.frequency {
                PineAlertFrequency::All => AlertFrequency::All,
                PineAlertFrequency::OnlyOnce | PineAlertFrequency::OncePerBar => {
                    AlertFrequency::OncePerBar
                }
                PineAlertFrequency::OncePerBarClose => AlertFrequency::OncePerBarClose,
            };
            if condition
                && let Some((template, context)) =
                    snapshot.message.as_ref().zip(event.context.as_ref())
            {
                event.message = crate::model::alert::message::render(template, context);
            }
        }
        fired.push((row.clone(), event));
        if user_frequency && snapshot.frequency == PineAlertFrequency::OnlyOnce {
            break;
        }
    }
}
