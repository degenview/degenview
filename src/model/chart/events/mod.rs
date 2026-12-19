//! Where events (a company's, or an economy's releases) sit on a chart: which bar one falls on,
//! and how markers that would overlap share a place. Prices play no part: markers never move a
//! scale.

#[cfg(test)]
mod tests;
pub mod text;

use crate::model::calendar::{EconomicEvent, Offer};
use crate::model::chart::canvas::LineAppearance;
use crate::model::chart::kind::LineDash;
use crate::model::chart::synthetic::SyntheticBar;
use degenview_fundamentals::{CorporateActions, Day, ResultsRelease};
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::session;
use degenview_market_core::market::session::forex;
use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 86_400_000;

/// Which events a chart marks. Data availability does not depend on it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct EventMarkers {
    pub dividends: bool,
    pub splits: bool,
    pub earnings: bool,
    /// The important releases of the economies a market's currencies belong to.
    pub economic: bool,
    /// The same switch for shares and cash indices, which are not marked unless asked.
    pub economic_on_stocks: bool,
    /// Of those, only the ones still to come.
    pub economic_only_future: bool,
    /// A line down the plot at each marked release.
    pub economic_breaks: LineAppearance,
}

impl Default for EventMarkers {
    fn default() -> Self {
        Self {
            dividends: true,
            splits: true,
            earnings: true,
            // TradingView's factory settings, seen 2026-12-19.
            economic: true,
            economic_on_stocks: false,
            economic_only_future: true,
            economic_breaks: LineAppearance {
                visible: false,
                color: None,
                dash: LineDash::Dashed,
                width: 1,
            },
        }
    }
}

impl EventMarkers {
    /// Whether a marker needs the corporate actions.
    pub fn actions(self) -> bool {
        self.dividends || self.splits
    }

    /// The switch for releases on a market that offers them as `offer`.
    pub fn economic_switch(&mut self, offer: Offer) -> &mut bool {
        match offer {
            Offer::Marked => &mut self.economic,
            Offer::OnRequest => &mut self.economic_on_stocks,
        }
    }

    /// These settings as they read on such a market: [`Self::economic`] is its own switch.
    pub fn resolved(mut self, offer: Option<Offer>) -> Self {
        self.economic = offer.is_some_and(|offer| *self.economic_switch(offer));
        self
    }

    pub fn shows(self, kind: EventKind) -> bool {
        match kind {
            EventKind::Earnings => self.earnings,
            EventKind::Dividend => self.dividends,
            EventKind::Split => self.splits,
            EventKind::Economic => self.economic,
        }
    }
}

/// The kinds of event, in the order markers of one bar stack from the bottom.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum EventKind {
    Earnings,
    Dividend,
    Split,
    Economic,
}

/// One event of a security: its kind, its New York date and its place in the list of its kind.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct EventRef {
    pub kind: EventKind,
    pub day: Day,
    /// For results and economic releases, the instant they became public. Actions take effect
    /// with their date.
    pub public_ms: Option<i64>,
    pub index: usize,
}

/// The New York date of the instant `ms`, and whether it is at or after the session's close.
pub fn new_york(ms: i64) -> (Day, bool) {
    let day = session::local_day(ms);
    (
        Day::from_epoch_days(day as i32),
        ms >= session::close_ms(day),
    )
}

/// The events `shown` asks for, in stacking order of their kinds.
pub fn events(
    actions: Option<&CorporateActions>,
    results: &[ResultsRelease],
    shown: EventMarkers,
) -> Vec<EventRef> {
    let dated = |kind, day, index| EventRef {
        kind,
        day,
        public_ms: None,
        index,
    };
    let earnings = results.iter().enumerate().map(|(index, release)| EventRef {
        kind: EventKind::Earnings,
        day: new_york(release.public_ms()).0,
        public_ms: Some(release.public_ms()),
        index,
    });
    let dividends = actions.into_iter().flat_map(|actions| {
        actions
            .dividends
            .iter()
            .enumerate()
            .map(move |(index, event)| dated(EventKind::Dividend, event.ex_date, index))
    });
    let splits = actions.into_iter().flat_map(|actions| {
        actions
            .splits
            .iter()
            .enumerate()
            .map(move |(index, event)| dated(EventKind::Split, event.ex_date, index))
    });
    earnings
        .chain(dividends)
        .chain(splits)
        .filter(|event| shown.shows(event.kind))
        .collect()
}

/// The releases of `countries` that `shown` asks for, `now_ms` being the moment the chart stands
/// at. `index` is the place in `releases`.
pub fn releases(
    releases: &[EconomicEvent],
    countries: &[&str],
    shown: EventMarkers,
    now_ms: i64,
) -> Vec<EventRef> {
    if !shown.economic || countries.is_empty() {
        return Vec::new();
    }
    releases
        .iter()
        .enumerate()
        .filter(|(_, release)| countries.contains(&release.country.as_str()))
        .filter(|(_, release)| !shown.economic_only_future || still_ahead(release, now_ms))
        .map(|(index, release)| {
            // Only the date known: the noon of it is on that date's bar of every market.
            let at = if release.exact_time {
                release.at_ms
            } else {
                start_of_date(release.at_ms) + DAY_MS / 2
            };
            EventRef {
                kind: EventKind::Economic,
                day: new_york(at).0,
                public_ms: Some(at),
                index,
            }
        })
        .collect()
}

/// Whether `release` is still to come at `now_ms`: to the end of its date where the time is not
/// known.
fn still_ahead(release: &EconomicEvent, now_ms: i64) -> bool {
    if release.exact_time {
        release.at_ms >= now_ms
    } else {
        start_of_date(release.at_ms) + DAY_MS > now_ms
    }
}

fn start_of_date(at_ms: i64) -> i64 {
    at_ms.div_euclid(DAY_MS) * DAY_MS
}

/// The bar that holds the instant `at`: the one trading then, else the next to trade. Past the
/// newest bar, the slot its bar will open in (`None` there when `future` is off); before the
/// oldest, nowhere.
pub fn bar_of_instant(
    at: i64,
    candles: &[Kline],
    calendar: Calendar,
    future: bool,
) -> Option<usize> {
    let first = candles.first()?.open_time;
    // Yahoo stamps a currency market's days at the midnight of the trading date they close on:
    // the instant is looked up by its own trading date there.
    let dated =
        !is_intraday(calendar) && calendar.grid.is_forex_day() && first.rem_euclid(DAY_MS) == 0;
    let at = if dated {
        forex::trading_day(at) * DAY_MS
    } else {
        at
    };
    if at < first {
        return None;
    }
    let after = candles.partition_point(|candle| candle.open_time <= at);
    let bar = after - 1;
    if at <= covered_until(&candles[bar], calendar) {
        return Some(bar);
    }
    if after < candles.len() {
        return Some(after);
    }
    let last = candles.last()?;
    let steps = calendar.steps(last.open_time, at).floor().max(1.0);
    future.then(|| candles.len() - 1 + steps as usize)
}

/// The date whose bar marks `event`. A chart whose bars are shorter than a day shows a release
/// made after the last hours it draws (the close, or 20:00 with the post market) on the next
/// session; a daily or longer bar keeps the date of the release.
pub fn marked_day(event: &EventRef, calendar: Calendar) -> Day {
    let too_late = event
        .public_ms
        .is_some_and(|at| at >= calendar.grid.day_close_ms(session::local_day(at)));
    event.day.plus(i32::from(is_intraday(calendar) && too_late))
}

/// The last instant `candle` holds: a bar shorter than a day until it stops trading, a longer
/// one to the end of its day, week or month, hours after the market shut.
fn covered_until(candle: &Kline, calendar: Calendar) -> i64 {
    // A series of samples has no bar ends of its own.
    if candle.close_time <= candle.open_time {
        calendar.after(candle.open_time, 1.0) - 1
    } else if is_intraday(calendar) {
        traded_until(candle, calendar)
    } else {
        candle.close_time
    }
}

/// When `candle` stopped trading. On a market with a New York session, a bar shorter than a day
/// ends with itself or with the last hours its chart draws of its day, and a longer one as
/// [`session::traded_until`] says; any other market trades to the end of its bar.
pub fn traded_until(candle: &Kline, calendar: Calendar) -> i64 {
    if !calendar.grid.is_us_session() {
        return candle.close_time;
    }
    if !is_intraday(calendar) {
        return session::traded_until(candle.close_time);
    }
    let day = calendar.grid.session_day(candle.open_time);
    candle.close_time.min(calendar.grid.day_close_ms(day))
}

fn is_intraday(calendar: Calendar) -> bool {
    calendar.timeframe.nominal_ms() < DAY_MS
}

/// The bar that marks `event`, as [`bar_of`] for its date. On bars shorter than a day a release
/// made while the market traded belongs to the bar it happened in, not to the session's first:
/// that one had traded before anyone knew.
pub fn bar_of_event(
    event: &EventRef,
    candles: &[Kline],
    calendar: Calendar,
    future: bool,
) -> Option<usize> {
    // A release has an instant of its own, whatever the market's hours.
    if let (EventKind::Economic, Some(at)) = (event.kind, event.public_ms) {
        return bar_of_instant(at, candles, calendar, future);
    }
    let first = bar_of(marked_day(event, calendar), candles, calendar, future)?;
    let Some(at) = event.public_ms.filter(|_| is_intraday(calendar)) else {
        return Some(first);
    };
    // Empty where the date's own slot lies past the newest bar: candles may lag the release by
    // a session or more.
    let from_date = candles.get(first..).unwrap_or_default();
    let passed = from_date.partition_point(|candle| traded_until(candle, calendar) <= at);
    if passed < from_date.len() {
        return Some(first + passed);
    }
    let last = candles.last()?;
    let steps = calendar.steps(last.open_time, at).floor().max(1.0);
    // Never before the slot its date opens in: a release made before that open waits for it.
    future.then(|| (candles.len() - 1 + steps as usize).max(first))
}

/// The bar, counted from the first of `candles`, that an event dated `day` (a New York date)
/// belongs to. A bar of a day or less takes the first one that trades on or after the date, so a
/// weekend or holiday date moves to the next session; a longer bar takes the one whose period
/// holds the date.
///
/// A date after the newest bar gets the slot its bar will open in, counted by `calendar`, which
/// is `candles.len()` or more; `None` there when `future` is off. A date before the oldest bar
/// is nowhere.
pub fn bar_of(day: Day, candles: &[Kline], calendar: Calendar, future: bool) -> Option<usize> {
    let day = i64::from(day.epoch_days());
    let last = candles.last()?;
    // A bar of a 24 hour chart's night opens on the evening before the date it counts for.
    let dated = |candle: &Kline| session::bar_day(calendar.grid.dated_ms(candle.open_time));
    if calendar.timeframe.nominal_ms() > DAY_MS {
        let after = candles.partition_point(|candle| dated(candle) <= day);
        if after == 0 {
            return None;
        }
        let ends = session::bar_day(calendar.after(last.open_time, 1.0));
        if after < candles.len() || day < ends {
            return Some(after - 1);
        }
    } else {
        let at = candles.partition_point(|candle| dated(candle) < day);
        if at == 0 && dated(&candles[0]) > day {
            return None;
        }
        if at < candles.len() {
            return Some(at);
        }
    }
    if !future {
        return None;
    }
    // The session's open lies inside the date's bar at every length; a weekend or holiday counts
    // as the next trading day.
    let steps = calendar
        .steps(last.open_time, calendar.grid.day_open_ms(day))
        .floor()
        .max(1.0);
    Some(candles.len() - 1 + steps as usize)
}

/// The constructed bar (Renko, Kagi and the like) that the market candle `source` went into.
pub fn constructed_bar_of(source: usize, bars: &[SyntheticBar]) -> Option<usize> {
    let at = bars.partition_point(|bar| bar.last_source < source);
    (at < bars.len()).then_some(at)
}

/// Which marker is meant, across frames: its kind and its newest event's date and instant.
pub type MarkerKey = (EventKind, Day, Option<i64>);

/// A marker to draw: one kind at one place, holding every event that landed there.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub kind: EventKind,
    /// Horizontal centre, in points.
    pub x: f32,
    /// 0 sits lowest; markers that would cover one another stack.
    pub row: usize,
    /// Oldest first.
    pub events: Vec<EventRef>,
}

impl Marker {
    pub fn key(&self) -> Option<MarkerKey> {
        self.events
            .last()
            .map(|event| (self.kind, event.day, event.public_ms))
    }
}

/// Lays out events at their horizontal positions with markers `width` points wide. Events of one
/// kind closer than that share a marker, at the newest one's place; markers that would cover one
/// another are stacked. A marker of releases stays at its first one's place instead: releases
/// come every few bars, and only so do two of their markers never stack as if of two kinds.
pub fn arrange(mut placed: Vec<(f32, EventRef)>, width: f32) -> Vec<Marker> {
    placed.sort_by_key(|(_, event)| (event.kind, event.day, event.public_ms, event.index));
    let mut markers: Vec<Marker> = Vec::new();
    // The left edge of the cluster being built: it does not creep with its members, so a long
    // run of close events still yields a marker every `width`.
    let mut opened_at = f32::NEG_INFINITY;
    for (x, event) in placed {
        match markers.last_mut() {
            Some(marker) if marker.kind == event.kind && x - opened_at < width => {
                if event.kind != EventKind::Economic {
                    marker.x = x;
                }
                marker.events.push(event);
            }
            _ => {
                opened_at = x;
                markers.push(Marker {
                    kind: event.kind,
                    x,
                    row: 0,
                    events: vec![event],
                });
            }
        }
    }
    // Kinds are in stacking order, so each marker only has to clear the ones before it.
    for at in 1..markers.len() {
        let (below, rest) = markers.split_at_mut(at);
        let marker = &mut rest[0];
        while below
            .iter()
            .any(|other| other.row == marker.row && (other.x - marker.x).abs() < width)
        {
            marker.row += 1;
        }
    }
    markers
}
