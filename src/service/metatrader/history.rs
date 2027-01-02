//! Read-only execution history from the connected account.

use super::positions::{Account, PositionChange};
use super::trading::{Failure, Receipt};
use super::{Bridge, State};
use crate::model::metatrader::{AccountCurrency, ExecutionPoint, TradeMarkers};
use crate::service::{notify::Notify, work_queue};
use degenview_brokers::Decimal;
use degenview_data::metatrader::ServerClock;
use degenview_market_core::lock::lock;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DAY: i64 = 86_400;
const DAYS: i64 = 30;
const REFRESH: Duration = Duration::from_secs(15);
const FULL_REFRESH: Duration = Duration::from_secs(15 * 60);
const OVERLAP: i64 = 120;
const BUSY_RETRY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Open,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    Close,
    Reverse,
}

#[derive(PartialEq)]
pub struct Deal {
    pub ticket: u64,
    pub order: u64,
    pub position: u64,
    pub symbol: String,
    /// Execution time as the terminal reports it, in broker-clock milliseconds.
    pub point: ExecutionPoint,
    pub volume: Decimal,
    pub entry: Entry,
    pub net: Option<Decimal>,
}

pub struct DealBook {
    pub account: Account,
    pub currency: AccountCurrency,
    pub deals: Vec<Deal>,
}

#[derive(Clone)]
pub struct Execution {
    pub symbol: String,
    pub position: u64,
    pub point: ExecutionPoint,
    pub volume: Decimal,
    pub net: Option<Decimal>,
    pub(crate) closing: bool,
    pub(crate) initial_entry: bool,
}

#[derive(Default)]
pub struct Performance {
    pub net: Decimal,
    pub drawdown: Decimal,
    pub wins: usize,
    pub closes: usize,
    pub profit_factor: Option<Decimal>,
    pub curve: Vec<(i64, Decimal)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryPeriod {
    Week,
    TwoWeeks,
    ThreeWeeks,
    #[default]
    Month,
}

impl HistoryPeriod {
    pub const ALL: [Self; 4] = [Self::Week, Self::TwoWeeks, Self::ThreeWeeks, Self::Month];

    pub const fn days(self) -> i64 {
        match self {
            Self::Week => 7,
            Self::TwoWeeks => 14,
            Self::ThreeWeeks => 21,
            Self::Month => DAYS,
        }
    }
}

struct Window {
    count: usize,
    // A missing broker amount makes totals and the curve incomplete.
    performance: Option<Performance>,
    positions: Vec<PositionSummary>,
}

#[derive(Clone)]
struct Series {
    executions: Arc<[Execution]>,
    windows: Arc<[Window; 4]>,
}

impl Series {
    fn new(executions: Arc<[Execution]>, utc_ms: i64) -> Self {
        let mut entries = HashMap::new();
        for fill in executions.iter().rev().filter(|fill| fill.initial_entry) {
            entries.entry(fill.position).or_insert(fill.point);
        }
        let windows = Self::counts(&executions, utc_ms).map(|count| Window {
            count,
            performance: performance(&executions[..count]),
            positions: summarize_positions(&executions[..count], &entries),
        });
        Self {
            executions,
            windows: Arc::new(windows),
        }
    }

    fn counts(executions: &[Execution], utc_ms: i64) -> [usize; 4] {
        HistoryPeriod::ALL.map(|period| {
            let cutoff = utc_ms - period.days() * DAY * 1_000;
            executions.partition_point(|fill| fill.point.time_ms >= cutoff)
        })
    }

    fn advanced(&self, utc_ms: i64) -> Option<Self> {
        (Self::counts(&self.executions, utc_ms) != self.windows.each_ref().map(|w| w.count))
            .then(|| Self::new(Arc::clone(&self.executions), utc_ms))
    }

    fn window(&self, period: HistoryPeriod) -> HistoryView<'_> {
        let window = &self.windows[period as usize];
        HistoryView {
            executions: &self.executions[..window.count],
            positions: &window.positions,
            performance: window.performance.as_ref(),
        }
    }
}

pub struct AccountHistory {
    all: Series,
    symbols: BTreeMap<String, Series>,
}

impl AccountHistory {
    pub(crate) fn new(executions: Arc<[Execution]>, utc_ms: i64) -> Self {
        let mut by_symbol = BTreeMap::<String, Vec<Execution>>::new();
        for fill in executions.iter() {
            if let Some(series) = by_symbol.get_mut(&fill.symbol) {
                series.push(fill.clone());
            } else {
                by_symbol.insert(fill.symbol.clone(), vec![fill.clone()]);
            }
        }
        Self {
            all: Series::new(executions, utc_ms),
            symbols: by_symbol
                .into_iter()
                .map(|(symbol, fills)| (symbol, Series::new(fills.into(), utc_ms)))
                .collect(),
        }
    }

    fn advanced(&self, utc_ms: i64) -> Option<Self> {
        let all = self.all.advanced(utc_ms)?;
        let symbols = self
            .symbols
            .iter()
            .map(|(symbol, series)| {
                let updated = series.advanced(utc_ms).unwrap_or_else(|| series.clone());
                (symbol.clone(), updated)
            })
            .collect();
        Some(Self { all, symbols })
    }

    pub fn symbols(&self) -> impl Iterator<Item = &str> {
        self.symbols.keys().map(String::as_str)
    }

    pub fn window(&self, period: HistoryPeriod, symbol: Option<&str>) -> HistoryView<'_> {
        match symbol {
            Some(symbol) => self
                .symbols
                .get(symbol)
                .map_or_else(HistoryView::default, |series| series.window(period)),
            None => self.all.window(period),
        }
    }
}

#[derive(Default)]
pub struct HistoryView<'a> {
    pub executions: &'a [Execution],
    pub positions: &'a [PositionSummary],
    pub performance: Option<&'a Performance>,
}

#[derive(Clone)]
pub struct PositionSummary {
    pub position: u64,
    pub symbol: String,
    pub first_entry: Option<ExecutionPoint>,
    pub last_exit: Option<ExecutionPoint>,
    pub activity_ms: i64,
    pub closes: usize,
    pub net: Option<Decimal>,
}

fn summarize_positions(
    fills: &[Execution],
    entries: &HashMap<u64, ExecutionPoint>,
) -> Vec<PositionSummary> {
    let mut positions = Vec::<PositionSummary>::new();
    let mut index = HashMap::new();
    for fill in fills {
        let row = *index.entry(fill.position).or_insert_with(|| {
            let row = positions.len();
            positions.push(PositionSummary {
                position: fill.position,
                symbol: fill.symbol.clone(),
                first_entry: entries.get(&fill.position).copied(),
                last_exit: None,
                activity_ms: fill.point.time_ms,
                closes: 0,
                net: Some(Decimal::ZERO),
            });
            row
        });
        let summary = &mut positions[row];
        if fill.closing {
            summary.closes += 1;
            summary.last_exit.get_or_insert(fill.point);
        }
        summary.net = summary
            .net
            .zip(fill.net)
            .and_then(|(total, net)| total.checked_add(net));
    }
    positions
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReportTable {
    #[default]
    Executions,
    Positions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportSelection {
    pub period: HistoryPeriod,
    pub symbol: Option<String>,
    pub table: ReportTable,
}

impl HistoryView<'_> {
    pub fn csv(&self, table: ReportTable, currency: &str) -> String {
        use crate::model::portfolio::csv::format_iso8601;
        use std::fmt::Write;

        let currency = spreadsheet_text(currency);
        let amount =
            |value: Option<Decimal>| value.map_or_else(String::new, |value| value.to_string());
        let mut csv = match table {
            ReportTable::Executions => "time_utc,symbol,position_id,side,volume_lots,price,net_profit,currency\r\n",
            ReportTable::Positions => "last_activity_utc,symbol,position_id,first_entry_utc,first_entry,last_exit_utc,last_exit,closing_executions,net_profit,currency\r\n",
        }.to_owned();
        match table {
            ReportTable::Executions => {
                for fill in self.executions {
                    let side = if fill.point.side == degenview_brokers::Side::Buy {
                        "BUY"
                    } else {
                        "SELL"
                    };
                    let _ = write!(
                        csv,
                        "{},{},{},{side},{},{},{},{currency}\r\n",
                        format_iso8601(fill.point.time_ms),
                        spreadsheet_text(&fill.symbol),
                        fill.position,
                        fill.volume,
                        fill.point.price,
                        amount(fill.net)
                    );
                }
            }
            ReportTable::Positions => {
                for position in self.positions {
                    let point = |point: Option<ExecutionPoint>| {
                        point.map_or_else(
                            || ",".to_owned(),
                            |point| format!("{},{}", format_iso8601(point.time_ms), point.price),
                        )
                    };
                    let _ = write!(
                        csv,
                        "{},{},{},{},{},{},{},{currency}\r\n",
                        format_iso8601(position.activity_ms),
                        spreadsheet_text(&position.symbol),
                        position.position,
                        point(position.first_entry),
                        point(position.last_exit),
                        position.closes,
                        amount(position.net)
                    );
                }
            }
        }
        csv
    }
}

fn spreadsheet_text(value: &str) -> String {
    let prefix = if value
        .trim_start()
        .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        || value.starts_with(['\t', '\r', '\n'])
    {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

pub enum ReportHistory {
    Loading,
    Unavailable,
    Ready(Arc<AccountHistory>),
}

#[derive(Default)]
pub(super) struct Cache {
    revision: u64,
    reading: bool,
    pub(super) next: Option<Instant>,
    archive: Option<Archive>,
    snapshot: Option<Snapshot>,
    failed: bool,
}

#[derive(Clone)]
struct Snapshot {
    account: Account,
    clock: ServerClock,
    markets: Arc<HashMap<String, Arc<TradeMarkers>>>,
    report: Arc<AccountHistory>,
}

impl Snapshot {
    fn matches(&self, state: &State, account: Option<&Account>) -> bool {
        connected(state)
            && self.clock == state.clock()
            && self.account.server == state.server
            && account.is_none_or(|account| *account == self.account)
    }
}

struct Archive {
    account: Account,
    clock: ServerClock,
    checked_through: i64,
    full_at: Instant,
    deals: BTreeMap<(i64, u64), Deal>,
}

impl Archive {
    fn refresh_from(&self, clock: ServerClock, cutoff: i64, now: i64) -> Option<i64> {
        (self.clock == clock
            && self.full_at.elapsed() < FULL_REFRESH
            && self.checked_through <= now)
            .then(|| (self.checked_through - OVERLAP).max(cutoff))
    }

    fn replace_since(&mut self, from: i64, cutoff: i64, now: i64, deals: Vec<Deal>) -> bool {
        self.checked_through = now;
        let old = self.deals.split_off(&(from * 1_000, 0));
        let recent = deal_index(deals);
        let mut changed = old != recent;
        self.deals.extend(recent);
        while self
            .deals
            .first_key_value()
            .is_some_and(|(key, _)| key.0 < cutoff * 1_000)
        {
            self.deals.pop_first();
            changed = true;
        }
        changed
    }
}

fn deal_index(deals: Vec<Deal>) -> BTreeMap<(i64, u64), Deal> {
    deals
        .into_iter()
        .map(|deal| ((deal.point.time_ms, deal.ticket), deal))
        .collect()
}

impl Cache {
    pub(super) fn reset(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }
}

fn connected(state: &State) -> bool {
    state.settings.enabled && state.status.connected && state.status.online && !state.redial
}

impl Bridge {
    pub fn trade_history_enabled(&self) -> bool {
        let state = lock(&self.state);
        state.settings.enabled && state.settings.show_trade_history
    }

    pub fn chart_trade_history(
        &self,
        account: Option<&Account>,
    ) -> Option<Arc<HashMap<String, Arc<TradeMarkers>>>> {
        let state = lock(&self.state);
        let snapshot = state.history.snapshot.as_ref()?;
        (state.settings.show_trade_history && snapshot.matches(&state, account))
            .then(|| Arc::clone(&snapshot.markets))
    }

    pub fn account_trade_history(&self, account: &Account) -> ReportHistory {
        let state = lock(&self.state);
        if let Some(snapshot) = &state.history.snapshot
            && snapshot.matches(&state, Some(account))
        {
            return ReportHistory::Ready(Arc::clone(&snapshot.report));
        }
        if !connected(&state) || state.history.failed {
            return ReportHistory::Unavailable;
        }
        ReportHistory::Loading
    }

    pub fn refresh_trade_history(self: &Arc<Self>, notify: Notify, report_open: bool) -> Duration {
        let (revision, clock, archive, previous_snapshot) = {
            let mut state = lock(&self.state);
            if !connected(&state)
                || !(report_open || state.settings.show_trade_history)
                || state.history.reading
            {
                return BUSY_RETRY;
            }
            if let Some(next) = state.history.next {
                let due = next.saturating_duration_since(Instant::now());
                if !due.is_zero() {
                    return due;
                }
            }
            state.history.reading = true;
            state.history.next = Some(Instant::now());
            (
                state.history.revision,
                state.clock(),
                state.history.archive.take(),
                state.history.snapshot.clone(),
            )
        };
        let bridge = Arc::clone(self);
        work_queue::submit(move || {
            bridge.read_trade_history(revision, clock, archive, previous_snapshot);
            notify.notify();
        });
        BUSY_RETRY
    }

    fn read_trade_history(
        &self,
        revision: u64,
        clock: ServerClock,
        mut archive: Option<Archive>,
        previous_snapshot: Option<Snapshot>,
    ) {
        let utc = crate::clock::now_ms() / 1_000;
        let now = clock.to_server(utc);
        let cutoff = clock.to_server(utc - DAYS * DAY);
        let since = archive
            .as_ref()
            .and_then(|archive| archive.refresh_from(clock, cutoff, now));
        let read = || {
            let mut wire = self.wire.try_lock().map_err(|_| Failure::Busy)?;
            {
                let state = lock(&self.state);
                if state.history.revision != revision || !connected(&state) {
                    return Err(Failure::Unavailable);
                }
            }
            let raw = wire.as_deref_mut().ok_or(Failure::Unavailable)?;
            let data = raw.deals(since.unwrap_or(cutoff), now + 60);
            if matches!(data, Err(Failure::Terminal(_))) {
                *wire = None;
                lock(&self.state).status.connected = false;
            }
            data
        };
        let mut next = REFRESH;
        let mut publish = None;
        let mut discard = false;
        let mut failed = None;
        match read() {
            Ok(book) => {
                failed = Some(false);
                let changed = if let (Some(from), Some(previous)) = (since, archive.as_mut()) {
                    if previous.account == book.account {
                        previous.replace_since(from, cutoff, now, book.deals)
                    } else {
                        // The terminal can switch accounts without reconnecting. Never
                        // merge an incremental answer from the new account into the old one.
                        archive = None;
                        next = Duration::ZERO;
                        discard = true;
                        false
                    }
                } else {
                    let replacement = Archive {
                        account: book.account,
                        clock,
                        checked_through: now,
                        full_at: Instant::now(),
                        deals: deal_index(book.deals),
                    };
                    let changed = archive.as_ref().is_none_or(|old| {
                        old.account != replacement.account
                            || old.clock != clock
                            || old.deals != replacement.deals
                    });
                    archive = Some(replacement);
                    changed
                };
                if changed && let Some(archive) = &archive {
                    publish = Some(Snapshot {
                        account: archive.account.clone(),
                        clock,
                        markets: Arc::new(trade_markers(archive.deals.values(), clock)),
                        report: Arc::new(account_history(archive, utc * 1_000)),
                    });
                } else if !discard
                    && let Some(snapshot) = previous_snapshot
                    && let Some(report) = snapshot.report.advanced(utc * 1_000)
                {
                    publish = Some(Snapshot {
                        report: Arc::new(report),
                        ..snapshot
                    });
                }
            }
            Err(Failure::Busy) => next = BUSY_RETRY,
            Err(_) => {
                archive = None;
                discard = true;
                failed = Some(true);
            }
        }
        let mut state = lock(&self.state);
        if state.history.revision != revision {
            return;
        }
        state.history.reading = false;
        if let Some(failed) = failed {
            state.history.failed = failed;
        }
        if state.history.next.is_some() {
            state.history.next = Some(Instant::now() + next);
        }
        state.history.archive = archive;
        if publish.is_some() || discard {
            state.history.snapshot = publish;
        }
    }

    /// The order can be confirmed before its deal history is updated. A read failure
    /// here leaves the confirmed close intact.
    pub(super) fn close_amount(
        &self,
        change: &PositionChange,
        receipt: &Receipt,
        generation: u64,
    ) -> Option<(AccountCurrency, Decimal)> {
        let now = crate::clock::now_ms() / 1_000;
        let volume = receipt.volume.to_string().parse::<Decimal>().ok()?;
        if volume <= Decimal::ZERO || (receipt.deal == 0 && receipt.order == 0) {
            return None;
        }
        for (attempt, millis) in [0, 150, 350, 650].into_iter().enumerate() {
            if millis > 0 {
                std::thread::sleep(Duration::from_millis(millis));
            }
            let result = self.with_trade_wire(|wire, current| {
                if generation != current {
                    return Err(Failure::PositionChanged);
                }
                let center = lock(&self.state).clock().to_server(now);
                // Most confirmations need only a few minutes of history. Retain a
                // wider final lookup for terminals whose history clock is different.
                let (from, to) = if attempt < 3 {
                    (center - 120, center + 120)
                } else {
                    (now - DAY, now + DAY)
                };
                let book = wire.deals(from, to)?;
                if book.account != change.account {
                    return Err(Failure::PositionChanged);
                }
                Ok(matched_close(&book.deals, change, receipt, volume)
                    .map(|amount| (book.currency, amount)))
            });
            match result {
                Ok(Some(amount)) => return Some(amount),
                Ok(None) | Err(Failure::Busy | Failure::Unavailable) => {}
                Err(_) => break,
            }
        }
        None
    }
}

fn matched_close(
    deals: &[Deal],
    change: &PositionChange,
    receipt: &Receipt,
    expected: Decimal,
) -> Option<Decimal> {
    let mut seen = HashSet::new();
    let mut volume = Decimal::ZERO;
    let mut amount = Decimal::ZERO;
    for deal in deals {
        let matches_receipt = (receipt.deal != 0 && deal.ticket == receipt.deal)
            || (receipt.order != 0 && deal.order == receipt.order);
        if matches_receipt
            && deal.position == change.position.identifier
            && deal.symbol == change.position.symbol
            && deal.point.side != change.position.side
            && deal.entry != Entry::Open
            && seen.insert(deal.ticket)
        {
            volume = volume.checked_add(deal.volume)?;
            amount = amount.checked_add(deal.net?)?;
        }
    }
    (volume == expected).then_some(amount)
}

struct Opening {
    point: ExecutionPoint,
    remaining: Decimal,
}

fn utc_execution(point: ExecutionPoint, clock: ServerClock) -> ExecutionPoint {
    let time = point.time_ms;
    ExecutionPoint {
        time_ms: clock
            .to_utc(time.div_euclid(1_000))
            .saturating_mul(1_000)
            .saturating_add(time.rem_euclid(1_000)),
        ..point
    }
}

fn account_history(archive: &Archive, utc_ms: i64) -> AccountHistory {
    let mut executions: Vec<_> = archive
        .deals
        .values()
        .map(|deal| (utc_execution(deal.point, archive.clock), deal))
        .collect();
    executions.sort_by_key(|(point, deal)| (point.time_ms, deal.ticket));
    AccountHistory::new(
        executions
            .into_iter()
            .rev()
            .map(|(point, deal)| Execution {
                symbol: deal.symbol.clone(),
                position: deal.position,
                point,
                volume: deal.volume,
                net: deal.net,
                closing: deal.entry != Entry::Open,
                initial_entry: deal.entry == Entry::Open && deal.order == deal.position,
            })
            .collect(),
        utc_ms,
    )
}

fn performance(executions: &[Execution]) -> Option<Performance> {
    let mut stats = Performance::default();
    let mut peak = Decimal::ZERO;
    let mut gains = Decimal::ZERO;
    let mut losses = Decimal::ZERO;
    let stride = executions.len().div_ceil(320).max(1);
    if let Some(first) = executions.last() {
        stats.curve.push((first.point.time_ms, Decimal::ZERO));
    }
    for (index, fill) in executions.iter().rev().enumerate() {
        let net = fill.net?;
        stats.net = stats.net.checked_add(net)?;
        peak = peak.max(stats.net);
        stats.drawdown = stats.drawdown.max(peak.checked_sub(stats.net)?);
        if (index + 1) % stride == 0 || index + 1 == executions.len() {
            stats.curve.push((fill.point.time_ms, stats.net));
        }
        if fill.closing {
            stats.closes += 1;
            if net > Decimal::ZERO {
                stats.wins += 1;
                gains = gains.checked_add(net)?;
            } else {
                losses = losses.checked_sub(net)?;
            }
        }
    }
    stats.profit_factor = gains.checked_div(losses);
    Some(stats)
}

fn trade_markers<'a>(
    deals: impl Iterator<Item = &'a Deal>,
    clock: ServerClock,
) -> HashMap<String, Arc<TradeMarkers>> {
    let mut seen = HashSet::new();
    let mut openings = HashMap::<u64, VecDeque<Opening>>::new();
    let mut markets = HashMap::<&str, TradeMarkers>::new();
    for deal in deals {
        if !seen.insert(deal.ticket) {
            continue;
        }
        let point = utc_execution(deal.point, clock);
        let trades = markets.entry(&deal.symbol).or_default();
        trades.fills.push(point);
        let entries = openings.entry(deal.position).or_default();
        if deal.entry == Entry::Open {
            entries.push_back(Opening {
                point,
                remaining: deal.volume,
            });
            continue;
        }
        let known = !entries.is_empty();
        let mut remaining = deal.volume;
        while remaining > Decimal::ZERO {
            let Some(opening) = entries
                .front_mut()
                .filter(|open| open.point.side != point.side)
            else {
                break;
            };
            let matched = opening.remaining.min(remaining);
            trades.links.push((opening.point, point));
            remaining -= matched;
            opening.remaining -= matched;
            if opening.remaining.is_zero() {
                entries.pop_front();
            }
        }
        if deal.entry == Entry::Reverse && known && entries.is_empty() && remaining > Decimal::ZERO
        {
            entries.push_back(Opening { point, remaining });
        }
    }
    markets
        .into_iter()
        .map(|(symbol, mut trades)| {
            // Candle lookups use UTC, including around a change in the broker's offset.
            trades.fills.sort_by_key(|fill| fill.time_ms);
            trades.links.sort_by_key(|(_, exit)| exit.time_ms);
            (symbol.to_owned(), Arc::new(trades))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::metatrader::{Position, PositionAction};
    use degenview_brokers::Side;

    fn deal(ticket: u64, position: u64, entry: Entry, side: Side, lots: i64) -> Deal {
        Deal {
            ticket,
            order: 50,
            position,
            symbol: "XAUUSD".into(),
            point: ExecutionPoint {
                time_ms: 1_800_000_000_000 + ticket as i64 * 1_000,
                price: 100.0,
                side,
            },
            volume: Decimal::from(lots),
            entry,
            net: Some(Decimal::from(-5)),
        }
    }

    #[test]
    fn metatrader_realized_amount_uses_only_the_confirmed_close_fills() {
        let change = PositionChange {
            account: Account {
                server: "Demo".into(),
                login: 1,
                mode: 0,
            },
            position: Position {
                ticket: 7,
                identifier: 11,
                symbol: "XAUUSD".into(),
                side: Side::Buy,
                lots: Decimal::from(2),
                entry: Decimal::from(100),
                sl: None,
                tp: None,
            },
            action: PositionAction::Close,
        };
        let receipt = Receipt {
            code: 10009,
            order: 50,
            deal: 2,
            volume: 2.0,
            comment: String::new(),
        };
        let mut other_order = deal(5, 11, Entry::Close, Side::Sell, 1);
        other_order.order = 51;
        let deals = [
            deal(1, 11, Entry::Open, Side::Buy, 2),
            deal(2, 11, Entry::Close, Side::Sell, 1),
            deal(3, 11, Entry::Close, Side::Sell, 1),
            deal(4, 12, Entry::Close, Side::Sell, 1),
            other_order,
        ];
        assert_eq!(
            matched_close(&deals, &change, &receipt, Decimal::from(2)),
            Some(Decimal::from(-10))
        );
        assert_eq!(
            matched_close(&deals[..2], &change, &receipt, Decimal::from(2)),
            None
        );
    }

    #[test]
    fn metatrader_history_links_partial_closes_and_reversals_by_position() {
        let deals = vec![
            deal(5, 11, Entry::Close, Side::Buy, 1),
            deal(1, 11, Entry::Open, Side::Buy, 2),
            deal(2, 11, Entry::Close, Side::Sell, 1),
            deal(3, 12, Entry::Close, Side::Sell, 1),
            deal(4, 11, Entry::Reverse, Side::Sell, 2),
        ];
        let index = deal_index(deals);
        let trades = &trade_markers(index.values(), ServerClock::UTC)["XAUUSD"];
        assert_eq!(trades.fills.len(), 5);
        assert_eq!(
            trades.links,
            [
                (trades.fills[0], trades.fills[1]),
                (trades.fills[0], trades.fills[3]),
                (trades.fills[3], trades.fills[4]),
            ]
        );
    }

    #[test]
    fn metatrader_history_refresh_replaces_only_the_overlap() {
        let clock = ServerClock::UTC;
        let sample = |ticket, second: i64| {
            let mut fill = deal(ticket, 11, Entry::Open, Side::Buy, 1);
            fill.point.time_ms = second * 1_000;
            fill
        };
        let mut archive = Archive {
            account: Account {
                server: "Demo".into(),
                login: 1,
                mode: 0,
            },
            clock,
            checked_through: 900,
            full_at: Instant::now(),
            deals: deal_index(vec![sample(1, 100), sample(2, 800)]),
        };
        assert_eq!(archive.refresh_from(clock, 90, 915), Some(780));
        assert_eq!(archive.refresh_from(clock, 90, 899), None);
        assert!(!archive.replace_since(780, 90, 915, vec![sample(2, 800)]));
        assert!(archive.replace_since(795, 90, 930, vec![sample(3, 925)]));
        assert_eq!(
            archive
                .deals
                .values()
                .map(|fill| fill.ticket)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert!(archive.replace_since(810, 101, 945, vec![sample(3, 925)]));
        assert_eq!(
            archive
                .deals
                .values()
                .map(|fill| fill.ticket)
                .collect::<Vec<_>>(),
            [3]
        );
    }

    #[test]
    fn metatrader_account_report_uses_cached_fills_once_and_keeps_opening_costs() {
        let mut opening = deal(1, 11, Entry::Open, Side::Buy, 2);
        opening.net = Some(Decimal::from(-2));
        let mut close = deal(2, 11, Entry::Close, Side::Sell, 1);
        close.net = Some(Decimal::from(10));
        let repeated_close = deal(3, 11, Entry::Close, Side::Sell, 1);
        let replay = deal(3, 11, Entry::Close, Side::Sell, 1);
        let archive = Archive {
            account: Account {
                server: "Demo".into(),
                login: 1,
                mode: 0,
            },
            clock: ServerClock::UTC,
            checked_through: 0,
            full_at: Instant::now(),
            deals: deal_index(vec![opening, close, repeated_close, replay]),
        };
        let history = account_history(&archive, 1_800_000_003_000);
        let view = history.window(HistoryPeriod::Month, None);
        let stats = view.performance.unwrap();
        assert_eq!(view.executions.len(), 3);
        assert_eq!(view.executions[0].net, Some(Decimal::from(-5)));
        assert_eq!((stats.wins, stats.closes), (1, 2));
        assert_eq!(stats.net, Decimal::from(3));
        assert_eq!(stats.drawdown, Decimal::from(5));
        assert_eq!(stats.profit_factor, Some(Decimal::from(2)));
        assert_eq!(stats.curve.last().unwrap().1, stats.net);
        let later = history
            .advanced(1_800_000_002_000 + 7 * DAY * 1_000)
            .unwrap();
        let view = later.window(HistoryPeriod::Week, None);
        assert_eq!(view.executions.len(), 2);
        assert_eq!(view.performance.unwrap().net, Decimal::from(5));
        assert_eq!(
            later.window(HistoryPeriod::TwoWeeks, None).executions.len(),
            3
        );
        assert!(Arc::ptr_eq(&history.all.executions, &later.all.executions));
    }

    #[test]
    fn metatrader_report_summarizes_partial_closes_and_exports_the_selected_symbol() {
        let now = 1_800_000_000_000;
        let fill = |symbol: &str, position, days, price, net, initial_entry| Execution {
            symbol: symbol.to_owned(),
            position,
            point: ExecutionPoint {
                time_ms: now - days * DAY * 1_000,
                price,
                side: if initial_entry { Side::Buy } else { Side::Sell },
            },
            volume: Decimal::ONE,
            net: Some(Decimal::from(net)),
            closing: !initial_entry,
            initial_entry,
        };
        let history = AccountHistory::new(
            vec![
                fill("EURUSD", 11, 1, 105.0, 12, false),
                fill("XAUUSD", 12, 2, 2000.0, 50, false),
                fill("EURUSD", 11, 3, 104.0, -2, false),
                fill("EURUSD", 11, 10, 100.0, -3, true),
            ]
            .into(),
            now,
        );
        let week = history.window(HistoryPeriod::Week, Some("EURUSD"));
        assert_eq!(week.executions.len(), 2);
        assert_eq!(week.performance.unwrap().net, Decimal::from(10));
        let [position] = week.positions else {
            panic!("expected one position")
        };
        assert_eq!(position.closes, 2);
        assert_eq!(position.first_entry.unwrap().price, 100.0);
        assert_eq!(position.last_exit.unwrap().price, 105.0);
        assert_eq!(position.net, Some(Decimal::from(10)));
        let positions = week.csv(ReportTable::Positions, "USD");
        assert_eq!(positions.lines().count(), 2);
        assert!(positions.contains(",105,2,10,\"USD\""));
        let executions = week.csv(ReportTable::Executions, "USD");
        assert_eq!(executions.lines().count(), 3);
        assert!(!executions.contains("XAUUSD"));
        assert!(executions.contains(",-2,\"USD\""));
        assert_eq!(
            history
                .window(HistoryPeriod::Month, Some("EURUSD"))
                .positions[0]
                .net,
            Some(Decimal::from(7))
        );
        assert!(
            history
                .window(HistoryPeriod::Week, Some("XAUUSD"))
                .positions[0]
                .first_entry
                .is_none()
        );
        assert!(
            history
                .window(HistoryPeriod::Week, Some("GBPUSD"))
                .executions
                .is_empty()
        );
        assert_eq!(
            spreadsheet_text("=BROKER, \"EURUSD\""),
            "\"'=BROKER, \"\"EURUSD\"\"\""
        );
    }
}
