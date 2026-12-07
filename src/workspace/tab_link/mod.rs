//! A tab's side of Tab Linking (see [`crate::model::tab::link`]).
//!
//! What the user does in a linked tab is queued in an outbox at the places the user acts (the
//! symbol picker, the watchlist, the timeframe buttons). What the group tells the tab is applied
//! with the commands those same places call (`switch_chart`, `apply_timeframe`) and never
//! touches the outbox, so a delivery cannot be announced again: the loop guard is structural, not
//! a comparison of values.

use super::ChartWorkspace;
use super::undo::Snapshot;
use crate::host::tab::link::TabLinkHost;
use crate::i18n::tr;
use crate::model::chart::sync::{ChartSyncSettings, SyncHub};
use crate::model::tab::link::{LinkKind, LinkOutbox, LinkSignal, Member};
use crate::model::watchlist::WatchlistInstrument;
use degenview_market_core::InstrumentId;
use eframe::egui;

/// A symbol a group asked this tab to show, until it has proved it can load. If the first fetch
/// fails with nothing on the chart, the tab goes back to what it showed and says so; the rest of
/// the group is unaffected.
pub(super) struct Probation {
    /// The whole market (provider and symbol): `BTCUSDT` on Coinbase is not `BTCUSDT` on Binance.
    market: InstrumentId,
    /// The name of what the chart the group addressed showed, to say the tab kept it.
    previous: String,
    /// Every chart given the market, the addressed one first and those that followed it with
    /// linked symbols after, each with what it showed.
    charts: Vec<(u64, Snapshot)>,
}

/// What a tab remembers about its link beyond its colour.
#[derive(Default)]
pub(super) struct LinkState {
    pub(super) outbox: LinkOutbox,
    /// The newest delivery applied per kind: an older one is stale and dropped.
    applied: [u64; 3],
    pub(super) probation: Option<Probation>,
    /// The switches shared by every tab of a colour; handed in by the app.
    host: Option<TabLinkHost>,
    /// Carries the group's pan and zoom to the focused chart, the way a layout's own hub carries
    /// one chart's to the others. The group is its only origin ([`LINK_ORIGIN`]).
    pub(super) hub: SyncHub,
    /// What the hub was last told to carry; a change resets it so nothing stale is replayed.
    pub(super) view_settings: ChartSyncSettings,
}

#[cfg(test)]
impl LinkState {
    /// A delivery sequence newer than any applied.
    pub(in crate::workspace) fn next_for_fuzz(&self) -> u64 {
        self.applied.iter().max().copied().unwrap_or(0) + 1
    }
}

/// The "chart" that navigated, as far as the hub is concerned: no real chart has this id.
const LINK_ORIGIN: u64 = u64::MAX;

impl LinkState {
    /// End of a frame of the tab's grid. `waiting`: the chart that follows the group had no bars
    /// this frame, so it was not asked to follow and nothing has been delivered to it yet.
    ///
    /// The hub ends a zoom burst with the first frame that did not zoom. A chart that was not
    /// asked to follow must not count that frame, or a zoom-only follower whose bars arrive a
    /// few frames later would find the burst over and the zoom lost.
    pub(super) fn end_frame(&mut self, waiting: bool) {
        if !waiting {
            self.hub.end_frame();
        }
    }

    /// The tab's series changed (another market, another timeframe): what the hub was carrying
    /// was about the old one, and the chart is back at its newest bars.
    pub(super) fn series_changed(&mut self) {
        self.hub.reset();
    }
}

fn slot(kind: LinkKind) -> usize {
    match kind {
        LinkKind::Symbol => 0,
        LinkKind::Interval => 1,
        LinkKind::View => 2,
    }
}

impl ChartWorkspace {
    /// The user put `item` on the focused chart. A tab with no colour says nothing.
    pub(super) fn announce_market(&mut self, item: &WatchlistInstrument) {
        if self.link.is_some() {
            self.link_state
                .outbox
                .push(LinkSignal::Market(Box::new(item.clone())));
        }
    }

    /// The user moved the tab to its current timeframe.
    pub(super) fn announce_timeframe(&mut self) {
        if self.link.is_some() {
            self.link_state
                .outbox
                .push(LinkSignal::Timeframe(self.timeframe()));
        }
    }

    /// Gives the tab the shared switches. Cheap to call every frame.
    pub fn set_link_host(&mut self, host: &TabLinkHost) {
        if self.link_state.host.is_none() {
            self.link_state.host = Some(host.clone());
        }
    }

    /// Whether the user did something the app has not collected yet.
    pub fn has_link_signals(&self) -> bool {
        !self.link_state.outbox.is_empty()
    }

    /// What a pan or zoom carries across tabs for this tab: Time is the position, Date range the
    /// zoom. Nothing while the tab has no colour or its group syncs neither.
    pub(super) fn link_view_settings(&self) -> ChartSyncSettings {
        match (self.link, &self.link_state.host) {
            (Some(color), Some(host)) => host.toggles(color).viewport(),
            _ => ChartSyncSettings {
                timeframe: false,
                relinked: false,
                horizontal_position: false,
                horizontal_zoom: false,
                symbol: false,
            },
        }
    }

    /// What the user did since the app last asked.
    pub fn take_link_signals(&mut self) -> Vec<LinkSignal> {
        self.link_state.outbox.take()
    }

    /// What the hub needs to know about this tab. The market row is only built for a tab that has
    /// a colour.
    pub fn link_member(&self) -> Member {
        Member {
            tab: self.id,
            color: self.link,
            market: self.link.and_then(|_| {
                self.focused_market_chart()
                    .map(|chart| Box::new(self.favorite_item(chart)))
            }),
            timeframe: self.timeframe(),
        }
    }

    /// Shows `item` on a chart as a link does, which is no undo step of its own: steps taken on
    /// the market the chart leaves that do not fit the new one are forgotten.
    fn switch_chart_outside_undo(
        &mut self,
        chart_id: u64,
        item: &crate::model::watchlist::WatchlistInstrument,
        ctx: &egui::Context,
    ) {
        if self.switch_chart(chart_id, item, ctx) {
            self.forget_steps_of_a_left_market(chart_id);
        }
    }

    fn forget_steps_of_a_left_market(&mut self, chart_id: u64) {
        let takes_indicators = self
            .charts
            .iter()
            .any(|chart| chart.id == chart_id && chart.takes_indicators());
        self.history
            .forget_for_new_market(chart_id, takes_indicators);
    }

    #[cfg(test)]
    pub(in crate::workspace) fn switch_chart_for_fuzz(
        &mut self,
        chart_id: u64,
        item: &crate::model::watchlist::WatchlistInstrument,
        ctx: &egui::Context,
    ) {
        self.switch_chart_outside_undo(chart_id, item, ctx);
    }

    /// Applies what the group says. Returns whether anything on the tab changed.
    ///
    /// * The symbol goes to the focused market chart only, keeping its settings, indicators,
    ///   drawings and timeframe; a tab with no market chart (blank, or a portfolio card in
    ///   focus) has nothing to change.
    /// * The timeframe is the whole tab's, or the focused chart's while its timeframes are
    ///   unlinked.
    /// * A tab in replay takes neither: a symbol or timeframe change would move the replay's
    ///   timeline from under it. It catches up with the group's next change.
    /// * A delivery older than one already applied is dropped.
    pub fn apply_link(&mut self, sequence: u64, signal: &LinkSignal, ctx: &egui::Context) -> bool {
        let kind = signal.kind();
        if self.link.is_none() || sequence <= self.link_state.applied[slot(kind)] {
            return false;
        }
        let changed = match signal {
            LinkSignal::Market(item) => {
                if self.replay.is_bar_visible() {
                    return false;
                }
                // With symbols linked a gauge or a card keeps what it shows and the linked
                // charts move.
                let addressed = self
                    .linked_target(item.instrument.source)
                    .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
                    .or_else(|| self.focused_market_chart());
                let Some(chart) = addressed else {
                    return false;
                };
                let chart_id = chart.id;
                let previous = self.favorite_item(chart).name;
                let before = Snapshot::market_of(chart);
                let shows_it = chart.source == item.instrument.source
                    && degenview_market_core::InstrumentId::new(chart.source, &chart.symbol)
                        .is_same_market(&item.instrument);
                if shows_it {
                    false
                } else {
                    // A delivery moves no focus, even when it goes past the focused gauge.
                    let focused = self.focused;
                    self.switch_chart_outside_undo(chart_id, item, ctx);
                    self.focused = focused;
                    let followers = self.follow_symbol(chart_id, ctx);
                    for (follower, _) in &followers {
                        self.forget_steps_of_a_left_market(*follower);
                    }
                    let mut charts = vec![(chart_id, before)];
                    charts.extend(followers);
                    self.link_state.probation = Some(Probation {
                        market: item.instrument.clone(),
                        previous,
                        charts,
                    });
                    true
                }
            }
            LinkSignal::Timeframe(timeframe) => {
                if self.replay.is_bar_visible() || self.timeframe() == *timeframe {
                    false
                } else {
                    self.apply_timeframe(*timeframe, ctx)
                }
            }
            // The focused chart follows it before it next draws (`follow_sync`), once it has bars:
            // a chart still loading keeps the event until there is something to move.
            LinkSignal::View(change) => {
                // An event under other switches than the last one starts the hub afresh, so a
                // half-finished zoom of the old kind is never finished under the new.
                let settings = self.link_view_settings();
                if settings != self.link_state.view_settings {
                    self.link_state.view_settings = settings;
                    self.link_state.hub.reset();
                }
                self.link_state.hub.publish(LINK_ORIGIN, *change);
                true
            }
        };
        self.link_state.applied[slot(kind)] = sequence;
        if changed {
            ctx.request_repaint();
        }
        changed
    }

    /// Watches a symbol the group asked for: once it has candles it is accepted; if its first
    /// fetch fails with none, the charts go back to what they showed. Called every frame, after
    /// the fetches were received.
    pub(super) fn tick_link_probation(&mut self, ctx: &egui::Context) {
        let Some(probation) = &self.link_state.probation else {
            return;
        };
        let shows_it = |id: u64| {
            self.charts.iter().find(|chart| {
                chart.id == id
                    && InstrumentId::new(chart.source, &chart.symbol)
                        .is_same_market(&probation.market)
            })
        };
        // The first of them still on the market answers for all: the others asked for the same.
        let Some(chart) = probation.charts.iter().find_map(|(id, _)| shows_it(*id)) else {
            // The user moved on, or removed them, before it settled.
            self.link_state.probation = None;
            return;
        };
        if !chart.candles.is_empty() {
            self.link_state.probation = None;
        } else if chart.error.is_some() && !chart.loading {
            let Some(Probation {
                market,
                previous,
                charts,
            }) = self.link_state.probation.take()
            else {
                return;
            };
            // Not announced: this is putting back what the tab had, not a choice of the user's.
            for (chart_id, before) in charts {
                let still_there = self.charts.iter().any(|chart| {
                    chart.id == chart_id
                        && InstrumentId::new(chart.source, &chart.symbol).is_same_market(&market)
                });
                if still_there {
                    // A market that takes indicators left them on the chart, with whatever was
                    // done to them while it loaded. One that takes none removed them.
                    let before = if market.source.takes_indicators() {
                        before.market_alone()
                    } else {
                        before
                    };
                    self.put_back(chart_id, before, ctx);
                    self.forget_steps_of_a_left_market(chart_id);
                }
            }
            self.say(
                tr!(
                    "Couldn\u{2019}t load {symbol}. This tab kept {previous}.",
                    symbol = market.symbol,
                    previous = previous
                ),
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests;
