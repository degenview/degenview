//! The watchlist quote state machine, free of threads and clocks of its own so every
//! rule is testable with a fake provider and explicit times.
//!
//! Sidebars (one per window) say which markets they need and whether they are on
//! screen. Needs are merged by market, so one that sits in three lists or two windows is
//! requested once. Prices come from one batched request per source per round, plus a
//! one shared ticker socket per streamed source. A source that fails or is rate limited backs off
//! alone, keeping its last prices marked stale; a symbol the provider rejects is found
//! by splitting the batch and then left out for ten minutes.

use super::book::WatchlistQuoteBook;
use super::provider::{QuoteProvider, Supply};
use crate::i18n::tr;
use crate::model::alert::AlertProviderHealth;
use crate::model::watchlist::daily_change::{DailyChange, day_of};
use crate::model::watchlist::quote::{
    Freshness, WatchlistQuote, confirmed_ms, evaluate_freshness, refresh_interval_secs,
};
use crate::service::provider_message::quote_message;
use degenview_market::error::{ErrorKind, ProviderError, Scope};
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market::venue::streams::StreamTick;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, InstrumentId, Listing, VenueSymbol};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct Config {
    /// How often the loop plans a round. Each source is refreshed at its own interval.
    pub poll_interval_ms: i64,
    /// A source that fails is tried again after this long (seconds), doubling up to the cap.
    pub failure_backoff: (f64, f64),
    /// A rate limit backs off further.
    pub rate_limit_backoff: (f64, f64),
    pub rejected_retry_ms: i64,
    /// What the engine remembers about a market nobody asks for is dropped after this long.
    pub idle_grace_ms: i64,
    /// Products of a streamed source the socket has not answered yet are filled from REST after
    /// this long...
    pub stream_fallback_delay_ms: i64,
    /// ...and any product the socket has been quiet about is refreshed from REST this often.
    pub stream_refresh_ms: i64,
    /// A REST refresh of a streamed market that gives no price a day ago borrows the one its last
    /// tick gave, for this long: a quiet market keeps its change instead of losing it every refresh.
    pub stream_reference_ms: i64,
    pub chain_lookups_per_round: usize,
    /// Markets whose UTC-day reference is looked up in one round.
    pub reference_lookups_per_round: usize,
    /// A market that gave no UTC-day reference (it has not traded since 00:00 UTC) is asked
    /// again after this long.
    pub reference_retry_ms: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_ms: 5_000,
            failure_backoff: (5.0, 30.0),
            rate_limit_backoff: (15.0, 60.0),
            rejected_retry_ms: 600_000,
            idle_grace_ms: 600_000,
            stream_fallback_delay_ms: 6_000,
            stream_refresh_ms: 30_000,
            stream_reference_ms: 600_000,
            chain_lookups_per_round: 5,
            reference_lookups_per_round: 5,
            reference_retry_ms: 300_000,
        }
    }
}

/// How long a look-up of a market's previous close may run before it is asked for again.
const REFERENCE_CLAIM_MS: i64 = 120_000;

/// How long a formula's request may be out before it is taken for lost: its lane may be waiting
/// on slow providers.
const FORMULA_CLAIM_MS: i64 = 600_000;

/// When a formula is next asked.
#[derive(Clone, Copy, Default)]
struct FormulaTurn {
    /// When the request now out was handed out.
    asked_ms: Option<i64>,
    next_ms: i64,
    backoff_secs: f64,
}

/// How long a sidebar's demand lasts without being renewed. A sidebar draws every
/// frame it is on screen; one on a background tab or in a hidden or covered window
/// draws none, so its demand lapses instead of polling for nobody.
pub const SIDEBAR_LEASE_MS: i64 = 3_000;

/// The least time between two passes that forget idle markets.
const PRUNE_EVERY_MS: i64 = 5_000;

/// The price a market's change since 00:00 UTC is measured from, for one UTC day.
#[derive(Clone, Copy, Debug)]
struct DayReference {
    day: i64,
    /// `None` when the market gave none that day, as of `looked_up_ms`.
    price: Option<f64>,
    looked_up_ms: i64,
}

struct Consumer {
    instruments: BTreeMap<String, InstrumentId>,
    active: bool,
    /// Demand that lapses unless renewed (see `SIDEBAR_LEASE_MS`).
    leased: bool,
    /// When the consumer last asked.
    seen_ms: i64,
    /// It waits for a price newer than that ([`Engine::press`]).
    presses: bool,
    /// The market it has selected, by instrument key: the only one of a source whose socket
    /// (`QuoteStream::named_only`) streams for the watchlist.
    focus: Option<String>,
}

#[derive(Clone)]
struct SourceState {
    backoff_secs: f64,
    next_allowed_ms: i64,
    last_poll_ms: i64,
    last_successful_quote_ms: Option<i64>,
    last_error: Option<String>,
}

impl Default for SourceState {
    fn default() -> Self {
        Self {
            backoff_secs: 0.0,
            next_allowed_ms: i64::MIN,
            last_poll_ms: i64::MIN / 2,
            last_successful_quote_ms: None,
            last_error: None,
        }
    }
}

/// What a fetch round decided to ask one of a source's markets.
#[derive(Clone, Debug)]
pub struct Planned {
    pub listing: Listing,
    /// `(instrument key, request)`.
    pub requests: Vec<(String, QuoteRequest)>,
}

/// A socket's tick, and when it arrived.
pub struct Arrived {
    pub tick: StreamTick,
    pub at_ms: i64,
}

pub struct Engine {
    book: WatchlistQuoteBook,
    config: Config,
    consumers: HashMap<u64, Consumer>,
    known: HashMap<String, WatchlistQuote>,
    /// When each price was last confirmed by its provider; what freshness is judged by.
    received: HashMap<String, i64>,
    /// Per listing: a source's markets are separate APIs, which fail and back off on their own.
    sources: HashMap<Listing, SourceState>,
    rejected: HashMap<String, i64>,
    chains: HashMap<String, String>,
    unresolved_chains: HashSet<String>,
    /// Per streamed source: the markets its shared socket carries, each with the instrument key
    /// whose price it is.
    stream_products: HashMap<DataSource, HashMap<VenueSymbol, String>>,
    /// When each streamed market was first asked for, by instrument key.
    stream_subscribed_at: HashMap<String, i64>,
    /// The price a day ago the last tick of each streamed market gave, and when: instrument key ->
    /// (price, time).
    stream_references: HashMap<String, (f64, i64)>,
    /// For markets whose ticks carry no market state: whether the last poll called each shut,
    /// and when it answered.
    polled_states: HashMap<String, (bool, i64)>,
    /// The last quote polled of each market that is polled beside its socket, and when it
    /// answered: what a tick is compared with, and completed from.
    polls: HashMap<String, (SourceQuote, i64)>,
    /// When each remembered market stopped being asked for (see `Config::idle_grace_ms`).
    idle_since: HashMap<String, i64>,
    last_prune_ms: i64,
    /// How the provider the engine runs on gets each source's prices.
    supplies: HashMap<Listing, Supply>,
    /// Per source: whether its trades come from the shared trade socket, for the selected row
    /// only, not every visible market (`QuoteStream::named_only`).
    named_only: HashMap<DataSource, bool>,
    /// What a crypto market's change is measured against (Settings ▸ Appearance). `known` holds
    /// the exchange's own figures whatever this is; the book gets them measured as it says.
    daily_change: DailyChange,
    /// Per market: the previous daily close, for `DailyChange::PreviousClose`.
    day_references: HashMap<String, DayReference>,
    /// Markets whose look-up is running in the background, and when it was handed out: a look-up
    /// the lane never ran, or that never came back, is asked again after `REFERENCE_CLAIM_MS`.
    reference_pending: HashMap<String, i64>,
    /// Per formula, by instrument key. A formula's markets are other providers', so it is asked
    /// outside the round and backs off on its own.
    formulas: HashMap<String, FormulaTurn>,
    /// The day of its own grid each source was last published on, so that the quotes of a source
    /// whose day has turned are shown again without waiting for a new price.
    day_seen: HashMap<DataSource, i64>,
}

impl Engine {
    pub fn new(book: WatchlistQuoteBook, config: Config, provider: &dyn QuoteProvider) -> Self {
        Self {
            book,
            config,
            consumers: HashMap::new(),
            known: HashMap::new(),
            received: HashMap::new(),
            sources: HashMap::new(),
            rejected: HashMap::new(),
            chains: HashMap::new(),
            unresolved_chains: HashSet::new(),
            stream_products: HashMap::new(),
            stream_subscribed_at: HashMap::new(),
            stream_references: HashMap::new(),
            polled_states: HashMap::new(),
            polls: HashMap::new(),
            idle_since: HashMap::new(),
            last_prune_ms: i64::MIN / 2,
            daily_change: DailyChange::default(),
            day_references: HashMap::new(),
            reference_pending: HashMap::new(),
            formulas: HashMap::new(),
            day_seen: HashMap::new(),
            supplies: DataSource::ALL
                .into_iter()
                .flat_map(|source| {
                    [Market::Spot, Market::Perpetual].map(|market| Listing::new(source, market))
                })
                .map(|listing| (listing, provider.supply(listing)))
                .collect(),
            named_only: DataSource::ALL
                .into_iter()
                .map(|source| (source, provider.named_only(source)))
                .collect(),
        }
    }

    fn supply(&self, listing: Listing) -> Supply {
        self.supplies[&listing]
    }

    /// Reads the provider's supplies and socket shapes again, for a key saved or removed since the
    /// engine started: an Alpaca socket opens when its keys arrive and closes when they go.
    pub fn refresh_supplies(&mut self, provider: &dyn QuoteProvider, now: i64) {
        for listing in self.supplies.keys().copied().collect::<Vec<_>>() {
            self.supplies.insert(listing, provider.supply(listing));
        }
        for source in DataSource::ALL {
            let focused = provider.named_only(source);
            self.named_only.insert(source, focused);
        }
        self.reconcile(now);
    }

    pub fn poll_interval_ms(&self) -> i64 {
        self.config.poll_interval_ms
    }

    // MARK: Subscriptions

    /// What `consumer` (a window's sidebar) needs now. An inactive consumer keeps its
    /// place but asks for nothing until it is active again.
    pub fn update(
        &mut self,
        consumer: u64,
        instruments: Vec<InstrumentId>,
        active: bool,
        now: i64,
    ) {
        self.put(consumer, instruments, active, false, now);
    }

    /// Like `update`, for a sidebar: the demand also lapses when it stops being renewed
    /// (a background tab, a hidden or covered window), see `expire_leases`.
    pub fn update_leased(
        &mut self,
        consumer: u64,
        instruments: Vec<InstrumentId>,
        active: bool,
        now: i64,
    ) {
        self.put(consumer, instruments, active, true, now);
    }

    fn put(
        &mut self,
        consumer: u64,
        instruments: Vec<InstrumentId>,
        active: bool,
        leased: bool,
        now: i64,
    ) {
        let instruments: BTreeMap<String, InstrumentId> = instruments
            .into_iter()
            .map(|instrument| (instrument.key(), instrument))
            .collect();
        // A sidebar republishes its rows every frame: an unchanged set only renews.
        if let Some(held) = self.consumers.get_mut(&consumer)
            && held.instruments == instruments
            && held.active == active
            && held.leased == leased
        {
            held.seen_ms = now;
            return;
        }
        // A consumer that is re-inserted keeps the row it had selected, unless that row is no
        // longer one of its own: a filtered-out row is no focus of its socket.
        let focus = self
            .consumers
            .get(&consumer)
            .and_then(|held| held.focus.clone())
            .filter(|focus| instruments.contains_key(focus));
        self.consumers.insert(
            consumer,
            Consumer {
                instruments,
                active,
                leased,
                seen_ms: now,
                presses: false,
                focus,
            },
        );
        self.reconcile(now);
    }

    /// Like `update`, for a consumer that waits for a new price of each market: the next round
    /// asks for those without an answer or a tick since now.
    pub fn press(&mut self, consumer: u64, instruments: Vec<InstrumentId>, now: i64) {
        self.update(consumer, instruments, true, now);
        if let Some(held) = self.consumers.get_mut(&consumer) {
            held.presses = true;
        }
    }

    /// Whether a consumer still waits for a new price of `instrument`.
    fn is_pressed(&self, key: &str, instrument: &InstrumentId) -> bool {
        let received = self.book.received_ms(instrument);
        let answered = received.max(self.book.unanswered_ms(instrument));
        self.consumers.values().any(|consumer| {
            consumer.presses
                && consumer.instruments.contains_key(key)
                && answered.is_none_or(|answered_ms| answered_ms < consumer.seen_ms)
        })
    }

    /// The market `consumer`'s sidebar has selected, by instrument key. A source whose socket
    /// is on the shared trade socket (`QuoteStream::named_only`) streams this one and nothing
    /// else; `None` leaves it unstreamed.
    pub fn set_focus(&mut self, consumer: u64, focus: Option<InstrumentId>, now: i64) {
        let Some(held) = self.consumers.get_mut(&consumer) else {
            return;
        };
        let focus = focus.map(|instrument| instrument.key());
        if held.focus == focus {
            return;
        }
        held.focus = focus;
        self.reconcile(now);
    }

    /// The markets the focused icons of active sidebars have selected, by instrument key.
    fn focus_keys(&self) -> HashSet<String> {
        self.consumers
            .values()
            .filter(|consumer| consumer.active)
            .filter_map(|consumer| consumer.focus.clone())
            .collect()
    }

    /// Silences leased consumers that stopped asking; true when any did. They keep their
    /// place and wake on their next `update_leased`.
    pub fn expire_leases(&mut self, now: i64) -> bool {
        // The loop calls this every tick, even with nothing subscribed: the moment to
        // forget markets that nobody has asked for in a while.
        let wanted = self.wanted();
        self.prune(&wanted, now);
        let mut expired = false;
        for consumer in self.consumers.values_mut() {
            if consumer.leased && consumer.active && now - consumer.seen_ms > SIDEBAR_LEASE_MS {
                consumer.active = false;
                expired = true;
            }
        }
        if expired {
            self.reconcile(now);
        }
        expired
    }

    /// A leased consumer is half way to lapsing: the caller asks the UI to draw so a
    /// visible sidebar renews (a hidden one will not, and lapses).
    pub fn lease_aging(&self, now: i64) -> bool {
        self.consumers.values().any(|consumer| {
            consumer.leased && consumer.active && now - consumer.seen_ms > SIDEBAR_LEASE_MS / 2
        })
    }

    pub fn release(&mut self, consumer: u64, now: i64) {
        self.consumers.remove(&consumer);
        self.reconcile(now);
    }

    /// Every market an active sidebar needs, once each.
    pub fn wanted(&self) -> BTreeMap<String, InstrumentId> {
        let mut wanted = BTreeMap::new();
        for consumer in self.consumers.values().filter(|consumer| consumer.active) {
            for (key, instrument) in &consumer.instruments {
                wanted
                    .entry(key.clone())
                    .or_insert_with(|| instrument.clone());
            }
        }
        wanted
    }

    #[cfg(test)]
    pub fn subscriber_count(&self, instrument: &InstrumentId) -> usize {
        let key = instrument.key();
        self.consumers
            .values()
            .filter(|consumer| consumer.active && consumer.instruments.contains_key(&key))
            .count()
    }

    pub fn has_subscriptions(&self) -> bool {
        self.consumers
            .values()
            .any(|consumer| consumer.active && !consumer.instruments.is_empty())
    }

    pub fn provider_health(&self) -> Vec<AlertProviderHealth> {
        let wanted = self.wanted();
        let mut listings: Vec<Listing> = wanted.values().map(InstrumentId::listing).collect();
        listings.sort_by_key(|listing| listing_order(*listing));
        listings.dedup();
        listings
            .into_iter()
            .map(|listing| {
                let state = self.sources.get(&listing).cloned().unwrap_or_default();
                let has_data_gap = wanted.iter().any(|(key, instrument)| {
                    instrument.listing() == listing
                        && self
                            .known
                            .get(key)
                            .is_none_or(|quote| !quote.freshness.is_current())
                });
                AlertProviderHealth {
                    source: listing.source,
                    market: listing.market,
                    last_successful_quote_ms: state.last_successful_quote_ms,
                    last_error: state.last_error,
                    retry_at_ms: (state.next_allowed_ms > 0).then_some(state.next_allowed_ms),
                    has_data_gap,
                }
            })
            .collect()
    }

    /// The products the shared socket of `source` should carry, sorted.
    pub fn stream_products(&self, source: DataSource) -> Vec<VenueSymbol> {
        let mut products: Vec<VenueSymbol> = self
            .stream_products
            .get(&source)
            .map(|products| products.keys().cloned().collect())
            .unwrap_or_default();
        products.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        products
    }

    fn reconcile(&mut self, now: i64) {
        let wanted = self.wanted();
        self.prune(&wanted, now);
        if wanted.is_empty() {
            self.stream_products.clear();
            return;
        }
        for (key, instrument) in &wanted {
            if self.supply(instrument.listing()) == Supply::None && !self.known.contains_key(key) {
                self.publish(
                    key,
                    WatchlistQuote::unsupported(Some(
                        if instrument.symbol.starts_with("portfolio:") {
                            tr!("Portfolio cards have no market quote")
                        } else {
                            tr!("Index charts have no market quote")
                        }
                        .to_owned(),
                    )),
                );
            }
        }
        // Prices that aged while nothing was polling must not read as live on return.
        self.age_quotes(now);
        self.sync_streams(&wanted, now);
    }

    /// Forgets markets nobody has asked for during the grace period: their prices, the
    /// moments they were confirmed, their refusals and socket bookkeeping. Without this a
    /// long session that imports, deletes and browses many markets only ever grows, and a
    /// market that returns hours later would show an hours-old price at once.
    fn prune(&mut self, wanted: &BTreeMap<String, InstrumentId>, now: i64) {
        // Reconciling and planning are frequent; forgetting is not urgent.
        if now - self.last_prune_ms < PRUNE_EVERY_MS {
            return;
        }
        self.last_prune_ms = now;
        let remembered: Vec<String> = self
            .known
            .keys()
            .chain(self.received.keys())
            .chain(self.rejected.keys())
            .chain(self.stream_subscribed_at.keys())
            .chain(self.stream_references.keys())
            .chain(self.polled_states.keys())
            .chain(self.polls.keys())
            .chain(self.unresolved_chains.iter())
            .chain(self.day_references.keys())
            .cloned()
            .collect();
        for key in &remembered {
            if wanted.contains_key(key) {
                self.idle_since.remove(key);
            } else {
                self.idle_since.entry(key.clone()).or_insert(now);
            }
        }
        let expired: Vec<String> = self
            .idle_since
            .iter()
            .filter(|(_, since)| now - **since > self.config.idle_grace_ms)
            .map(|(key, _)| key.clone())
            .collect();
        if expired.is_empty() {
            return;
        }
        for key in &expired {
            self.idle_since.remove(key);
            self.known.remove(key);
            self.received.remove(key);
            self.rejected.remove(key);
            self.stream_subscribed_at.remove(key);
            self.stream_references.remove(key);
            self.polled_states.remove(key);
            self.polls.remove(key);
            self.unresolved_chains.remove(key);
            self.day_references.remove(key);
            self.formulas.remove(key);
        }
        self.book.remove(&expired);
    }

    #[cfg(test)]
    pub fn remembered_markets(&self) -> usize {
        self.known.len()
            + self.received.len()
            + self.rejected.len()
            + self.stream_subscribed_at.len()
            + self.stream_references.len()
            + self.polled_states.len()
            + self.polls.len()
            + self.unresolved_chains.len()
            + self.day_references.len()
            + self.idle_since.len()
    }

    fn sync_streams(&mut self, wanted: &BTreeMap<String, InstrumentId>, now: i64) {
        let focused = self.focus_keys();
        let mut streams: HashMap<DataSource, HashMap<VenueSymbol, String>> = HashMap::new();
        for (key, instrument) in wanted {
            if self.supply(instrument.listing()) != Supply::Streamed {
                continue;
            }
            // The fallback poll starts from when the market was first asked for, whether or not
            // the socket carries it this moment.
            self.stream_subscribed_at.entry(key.clone()).or_insert(now);
            // Option contracts are another stream, which no watchlist quote socket carries.
            if instrument.source.option(&instrument.symbol).is_some() {
                continue;
            }
            let named_only = self
                .named_only
                .get(&instrument.source)
                .copied()
                .unwrap_or(false);
            if named_only && !focused.contains(key) {
                continue;
            }
            streams
                .entry(instrument.source)
                .or_default()
                .insert(instrument.venue_symbol(), key.clone());
        }
        self.stream_products = streams;
    }

    // MARK: Planning a round

    /// DEX pairs saved without a known network, to look up this round.
    pub fn missing_chains(&self) -> Vec<InstrumentId> {
        self.wanted()
            .into_iter()
            .filter(|(key, instrument)| {
                self.supply(instrument.listing()) == Supply::Pools
                    && !self.chains.contains_key(key)
                    && !self.unresolved_chains.contains(key)
            })
            .map(|(_, instrument)| instrument)
            .take(self.config.chain_lookups_per_round)
            .collect()
    }

    pub fn set_chain(&mut self, instrument: &InstrumentId, chain: Option<String>) {
        let key = instrument.key();
        match chain {
            Some(chain) => {
                self.chains.insert(key, chain);
            }
            None => {
                // Don't ask again this session; the row keeps its dash and says why.
                self.unresolved_chains.insert(key.clone());
                self.publish(
                    &key,
                    WatchlistQuote {
                        freshness: Freshness::Unavailable,
                        note: Some(tr!("Couldn't find this pair's network").to_owned()),
                        ..WatchlistQuote::default()
                    },
                );
            }
        }
    }

    // MARK: Change since 00:00 UTC

    /// Takes the choice of what a crypto market's change is measured against, and shows every
    /// price again as it says.
    pub fn set_daily_change(&mut self, choice: DailyChange, now: i64) {
        if self.daily_change == choice {
            return;
        }
        self.daily_change = choice;
        let all = self.known.clone();
        self.book.apply(self.measured(all, now));
    }

    /// Markets whose previous daily close is not known for today, to look up this round.
    pub fn missing_references(&self, now: i64) -> Vec<InstrumentId> {
        if self.daily_change != DailyChange::PreviousClose {
            return Vec::new();
        }
        self.wanted()
            .into_iter()
            .filter(|(key, instrument)| {
                let Some(grid) = DailyChange::day_grid(instrument.source) else {
                    return false;
                };
                match self.day_references.get(key) {
                    None => true,
                    Some(reference) if reference.day != day_of(grid, now) => true,
                    Some(reference) => {
                        reference.price.is_none()
                            && now - reference.looked_up_ms >= self.config.reference_retry_ms
                    }
                }
            })
            .map(|(_, instrument)| instrument)
            .take(self.config.reference_lookups_per_round)
            .collect()
    }

    /// [`Self::missing_references`] that no look-up is running for, handed out: the caller runs
    /// each in the background and reports it with [`Self::set_reference`].
    pub fn claim_references(&mut self, now: i64) -> Vec<InstrumentId> {
        self.reference_pending
            .retain(|_, since| now - *since < REFERENCE_CLAIM_MS);
        let pending = &self.reference_pending;
        let due: Vec<InstrumentId> = self
            .missing_references(now)
            .into_iter()
            .filter(|instrument| !pending.contains_key(&instrument.key()))
            .collect();
        for instrument in &due {
            self.reference_pending.insert(instrument.key(), now);
        }
        due
    }

    /// Records what a look-up found (`None`: the market has not traded today, or the look-up
    /// failed) and shows the market's price measured from it.
    pub fn set_reference(&mut self, instrument: &InstrumentId, price: Option<f64>, now: i64) {
        let Some(grid) = DailyChange::day_grid(instrument.source) else {
            return;
        };
        let key = instrument.key();
        self.reference_pending.remove(&key);
        self.day_references.insert(
            key.clone(),
            DayReference {
                day: day_of(grid, now),
                price,
                looked_up_ms: now,
            },
        );
        if let Some(quote) = self.known.get(&key) {
            let updates = HashMap::from([(key, quote.clone())]);
            self.book.apply(self.measured(updates, now));
        }
    }

    /// `quotes` as the book shows them: with `DailyChange::PreviousClose`, a crypto or forex
    /// market's change is measured from its previous daily close, once that is known for today.
    /// Until then it keeps the exchange's own rolling figure rather than going blank.
    fn measured(
        &self,
        mut quotes: HashMap<String, WatchlistQuote>,
        now: i64,
    ) -> HashMap<String, WatchlistQuote> {
        if self.daily_change != DailyChange::PreviousClose {
            return quotes;
        }
        for (key, quote) in &mut quotes {
            let Some(grid) = self.source_of(key).and_then(DailyChange::day_grid) else {
                continue;
            };
            let previous = self
                .day_references
                .get(key)
                .filter(|reference| reference.day == day_of(grid, now))
                .and_then(|reference| reference.price);
            if let Some(previous) = previous {
                *quote = quote.since_previous_close(previous);
            }
        }
        quotes
    }

    /// Shows a source's quotes again, measured against today's reference, once its day has turned:
    /// a market that is quiet at the turn has no price to republish them with.
    fn turn_days(&mut self, now: i64) {
        let mut turned: HashSet<DataSource> = HashSet::new();
        for key in self.known.keys() {
            let Some(source) = self.source_of(key) else {
                continue;
            };
            let Some(grid) = DailyChange::day_grid(source) else {
                continue;
            };
            let day = day_of(grid, now);
            if self.day_seen.get(&source) != Some(&day) {
                turned.insert(source);
            }
        }
        for source in &turned {
            if let Some(grid) = DailyChange::day_grid(*source) {
                self.day_seen.insert(*source, day_of(grid, now));
            }
        }
        if turned.is_empty() {
            return;
        }
        let quotes: HashMap<String, WatchlistQuote> = self
            .known
            .iter()
            .filter(|(key, _)| {
                self.source_of(key)
                    .is_some_and(|source| turned.contains(&source))
            })
            .map(|(key, quote)| (key.clone(), quote.clone()))
            .collect();
        self.book.apply(self.measured(quotes, now));
    }

    /// Whether to poll `instrument` now.
    fn is_polled(&self, key: &str, instrument: &InstrumentId, now: i64) -> bool {
        if self.rejected.get(key).is_some_and(|until| *until > now) {
            return false;
        }
        match self.supply(instrument.listing()) {
            Supply::None => false,
            // Ticks don't stand in for these sources' quotes
            // ([`DataSource::polls_beside_its_stream`]).
            Supply::Streamed if instrument.source.polls_beside_its_stream() => true,
            Supply::Streamed if self.is_pressed(key, instrument) => true,
            Supply::Streamed => {
                // The socket supplies prices; REST fills a product it has not answered, and
                // refreshes one it has gone quiet on, so a thin market's price never ages.
                if let Some(last) = self.received.get(key) {
                    return now - last >= self.config.stream_refresh_ms;
                }
                self.stream_subscribed_at
                    .get(key)
                    .is_some_and(|since| now - since >= self.config.stream_fallback_delay_ms)
            }
            Supply::Pools => self.chains.contains_key(key),
            Supply::Polled => true,
        }
    }

    /// Whether `listing` may be asked now: not while it backs off from a failure.
    fn is_allowed(&self, listing: Listing, now: i64) -> bool {
        self.sources
            .get(&listing)
            .is_none_or(|state| now >= state.next_allowed_ms)
    }

    fn is_due(&self, listing: Listing, now: i64) -> bool {
        if !self.is_allowed(listing, now) {
            return false;
        }
        let state = self.sources.get(&listing).cloned().unwrap_or_default();
        // A second of slack: rounds drift a little late.
        now - state.last_poll_ms >= refresh_interval_secs(listing.source) as i64 * 1_000 - 1_000
    }

    /// The formulas that are due, handed out in up to two batches: the caller asks each in the
    /// background with [`fetch_claimed`], as their markets' providers may keep a request waiting
    /// for seconds, and no other price waits with it. Those with a market whose host spaces its
    /// requests are apart from the rest.
    pub fn claim_formulas(&mut self, now: i64) -> Vec<Planned> {
        let wanted = self.wanted();
        let interval = refresh_interval_secs(DataSource::Formula) as i64 * 1_000 - 1_000;
        let mut batches: BTreeMap<bool, Planned> = BTreeMap::new();
        for (key, instrument) in &wanted {
            if instrument.source != DataSource::Formula || !self.is_polled(key, instrument, now) {
                continue;
            }
            let turn = self.formulas.entry(key.clone()).or_default();
            let out = turn.asked_ms.is_some_and(|at| now - at < FORMULA_CLAIM_MS);
            if out || now < turn.next_ms {
                continue;
            }
            turn.asked_ms = Some(now);
            turn.next_ms = now + interval;
            let request = QuoteRequest {
                symbol: instrument.venue_symbol(),
                chain: None,
            };
            let paced = crate::service::work_queue::is_paced_formula(&instrument.symbol);
            batches
                .entry(paced)
                .or_insert_with(|| Planned {
                    listing: instrument.listing(),
                    requests: Vec::new(),
                })
                .requests
                .push((key.clone(), request));
        }
        batches.into_values().collect()
    }

    /// One round: every due listing but the formulas' gets one batched request.
    pub fn plan(&mut self, now: i64) -> Vec<Planned> {
        let wanted = self.wanted();
        self.prune(&wanted, now);
        self.age_quotes(now);
        self.turn_days(now);
        let mut by_listing: BTreeMap<(u8, bool), Planned> = BTreeMap::new();
        let mut pressed: HashSet<&str> = HashSet::new();
        for (key, instrument) in &wanted {
            if instrument.source == DataSource::Formula || !self.is_polled(key, instrument, now) {
                continue;
            }
            if self.is_pressed(key, instrument) {
                pressed.insert(key);
            }
            let listing = instrument.listing();
            let request = QuoteRequest {
                symbol: instrument.venue_symbol(),
                chain: self.chains.get(key).cloned(),
            };
            by_listing
                .entry(listing_order(listing))
                .or_insert_with(|| Planned {
                    listing,
                    requests: Vec::new(),
                })
                .requests
                .push((key.clone(), request));
        }
        let mut plan = Vec::new();
        for mut planned in by_listing.into_values() {
            if self.is_due(planned.listing, now) {
                self.sources
                    .entry(planned.listing)
                    .or_default()
                    .last_poll_ms = now;
                plan.push(planned);
                continue;
            }
            // A market nobody has asked about yet, or one a consumer waits for, is asked at once,
            // alone, rather than after its source's interval (a minute for the crypto market
            // caps); the source's own rounds keep their time.
            planned
                .requests
                .retain(|(key, _)| !self.known.contains_key(key) || pressed.contains(key.as_str()));
            if !planned.requests.is_empty() && self.is_allowed(planned.listing, now) {
                plan.push(planned);
            }
        }
        plan
    }

    // MARK: Applying results

    /// Takes in a formula batch: each formula that failed waits by its own count.
    fn schedule_formulas(
        &mut self,
        planned: &Planned,
        failed: &HashMap<&str, &ProviderError>,
        now: i64,
    ) {
        for (key, request) in &planned.requests {
            let Some(turn) = self.formulas.get_mut(key) else {
                continue;
            };
            turn.asked_ms = None;
            let Some(failure) = failed.get(request.symbol.as_str()) else {
                turn.backoff_secs = 0.0;
                continue;
            };
            // Never sooner than a formula that answered.
            if failure.kind == ErrorKind::MissingKey {
                turn.next_ms = turn.next_ms.max(now + 60_000);
                continue;
            }
            let (low, high) = if failure.is_rate_limited() {
                self.config.rate_limit_backoff
            } else {
                self.config.failure_backoff
            };
            turn.backoff_secs = (turn.backoff_secs * 2.0).max(low).min(high);
            turn.next_ms = turn.next_ms.max(now + (turn.backoff_secs * 1_000.0) as i64);
        }
    }

    /// Takes in the answer to what was `planned`, asked at `asked_ms`. A price in it is known to be
    /// no older than that: the provider may have read it at once and then kept it back, or been slow
    /// to send it.
    pub fn apply(&mut self, planned: &Planned, outcome: &Outcome, asked_ms: i64, now: i64) {
        let source = planned.listing.source;
        let mut state = self
            .sources
            .get(&planned.listing)
            .cloned()
            .unwrap_or_default();
        let mut updates: HashMap<String, WatchlistQuote> = HashMap::new();
        let (mut priced, mut unanswered) = (Vec::new(), Vec::new());

        // Why each failed symbol failed; the first reason wins.
        let mut failed: HashMap<&str, &ProviderError> = HashMap::new();
        for (symbols, failure) in &outcome.failed {
            for symbol in symbols {
                failed.entry(symbol.as_str()).or_insert(failure);
            }
        }
        let source_answered = !outcome.quotes.is_empty() || outcome.complete;
        if source == DataSource::Formula {
            self.schedule_formulas(planned, &failed, now);
        }
        if outcome.provisional {
            state.last_poll_ms = i64::MIN / 2;
        }
        match outcome.worst_failure() {
            // One formula's failing market says nothing of the others', which ask other hosts:
            // it waits by its own turn.
            Some(failure) if source == DataSource::Formula => {
                state.last_error = Some(quote_message(failure));
            }
            Some(failure) if failure.kind == ErrorKind::MissingKey => {
                state.next_allowed_ms = now + 60_000;
                state.last_error = Some(quote_message(failure));
            }
            Some(failure) => {
                let (low, high) = if failure.is_rate_limited() {
                    self.config.rate_limit_backoff
                } else {
                    self.config.failure_backoff
                };
                state.backoff_secs = (state.backoff_secs * 2.0).max(low).min(high);
                state.next_allowed_ms = now + (state.backoff_secs * 1_000.0) as i64;
                state.last_error = Some(quote_message(failure));
            }
            None => {
                state.backoff_secs = 0.0;
                state.next_allowed_ms = i64::MIN;
                // A symbol is only called bad when its neighbours answered; if nothing did,
                // the source is down.
                state.last_error =
                    (!source_answered).then(|| tr!("The provider returned no quote").to_owned());
            }
        }
        if !outcome.quotes.is_empty() {
            state.last_successful_quote_ms = Some(now);
        }

        for (key, request) in &planned.requests {
            if !outcome.quotes.contains_key(request.symbol.as_str()) {
                unanswered.push((key.clone(), asked_ms));
            }
            // A tick may only take the state this round answers.
            self.polled_states.remove(key);
            if let Some(quote) = outcome.quotes.get(request.symbol.as_str()) {
                let quote = self.with_stream_reference(planned.listing, key, quote.clone(), now);
                let mut row =
                    WatchlistQuote::from_source((request.symbol.as_str(), source), &quote, now);
                if quote.trade_time_unknown {
                    row.timestamp_ms = self.traded_by(key, &quote);
                }
                updates.insert(key.clone(), row);
                if source.polls_beside_its_stream() {
                    self.polls.insert(key.clone(), (quote.clone(), now));
                }
                self.received.insert(key.clone(), now);
                priced.push((key.clone(), asked_ms));
                self.rejected.remove(key);
                if source.ticks_lack_market_state() {
                    self.polled_states
                        .insert(key.clone(), (quote.market_closed, now));
                }
            } else if let Some(failure) = failed.get(request.symbol.as_str()) {
                updates.insert(
                    key.clone(),
                    match failure.kind {
                        ErrorKind::MissingKey => {
                            WatchlistQuote::unsupported(Some(quote_message(failure)))
                        }
                        _ => self.fallback(key, Some(quote_message(failure))),
                    },
                );
            } else if source_answered && outcome.rejected.contains(request.symbol.as_str()) {
                self.rejected
                    .insert(key.clone(), now + self.config.rejected_retry_ms);
                updates.insert(
                    key.clone(),
                    WatchlistQuote {
                        freshness: Freshness::Unavailable,
                        note: Some(tr!("The provider doesn't know this market").to_owned()),
                        ..WatchlistQuote::default()
                    },
                );
            } else {
                updates.insert(
                    key.clone(),
                    self.fallback(key, Some(tr!("The provider returned no quote").to_owned())),
                );
            }
        }
        self.sources.insert(planned.listing, state);
        for (key, quote) in &updates {
            self.known.insert(key.clone(), quote.clone());
        }
        self.book.apply(self.measured(updates, now));
        self.book.note_received(priced);
        self.book.note_unanswered(unanswered);
    }

    /// A time by which `polled`'s price had traded, for an answer that does not give one: that of
    /// the same price already shown, else the poll before it where the price has moved since.
    fn traded_by(&self, key: &str, polled: &SourceQuote) -> Option<i64> {
        let shown = self
            .known
            .get(key)
            .filter(|shown| shown.last == Some(polled.price))
            .and_then(|shown| shown.timestamp_ms);
        shown.or_else(|| {
            let (before, _) = self.polls.get(key)?;
            before.timestamp_ms.filter(|_| before.price != polled.price)
        })
    }

    /// A tick set against the last poll of its market; `None` for one the poll already saw,
    /// which was queued while it ran and would roll the row back.
    fn since_poll(
        &self,
        source: DataSource,
        key: &str,
        mut tick: SourceQuote,
        now: i64,
    ) -> Option<SourceQuote> {
        let Some((poll, answered)) = self.polls.get(key) else {
            return Some(tick);
        };
        if let (Some(traded), Some(polled)) = (tick.timestamp_ms, poll.timestamp_ms)
            && traded < polled
        {
            return None;
        }
        if source.ticks_are_bare_trades() && now - answered <= self.config.stream_reference_ms {
            tick.previous_day_price = poll.previous_day_price;
            tick.volume_24h = poll.volume_24h;
            tick.volume_kind = poll.volume_kind;
            // A trade is no word on the extended hours: keep the poll's price for them, or the
            // row would drop the price it was showing after hours — but only while it still
            // holds. The first regular trade of a new session must drop yesterday's, or the row
            // would keep showing yesterday's close as its own after the open.
            tick.extended = poll.extended.filter(|extended| extended.holds_at(now));
        }
        Some(tick)
    }

    /// `quote` of a streamed market with the price a day ago its last tick gave, when REST gives
    /// none and that tick is recent enough to still say what a day ago was.
    fn with_stream_reference(
        &self,
        listing: Listing,
        key: &str,
        quote: SourceQuote,
        now: i64,
    ) -> SourceQuote {
        if quote.previous_day_price.is_some()
            || self.supply(listing) != Supply::Streamed
            // Its ticks only repeat what its polls read, and may be a day older.
            || listing.source.polls_beside_its_stream()
        {
            return quote;
        }
        let reference = self
            .stream_references
            .get(key)
            .filter(|(_, taken)| now - taken <= self.config.stream_reference_ms)
            .map(|(price, _)| *price);
        SourceQuote {
            previous_day_price: reference,
            ..quote
        }
    }

    /// The last known price, marked stale; or an unavailable quote if there never was one.
    fn fallback(&self, key: &str, note: Option<String>) -> WatchlistQuote {
        match self.known.get(key) {
            Some(last) if last.last.is_some() => last.with_freshness(Freshness::Stale),
            _ => WatchlistQuote {
                freshness: Freshness::Unavailable,
                note,
                ..WatchlistQuote::default()
            },
        }
    }

    fn publish(&mut self, key: &str, quote: WatchlistQuote) {
        self.known.insert(key.to_owned(), quote.clone());
        self.book.apply(HashMap::from([(key.to_owned(), quote)]));
    }

    /// Downgrades prices whose window has passed since they were stamped.
    pub fn age_quotes(&mut self, now: i64) {
        let mut updates = HashMap::new();
        for (key, quote) in &self.known {
            if !quote.freshness.is_current() {
                continue;
            }
            let (Some(confirmed), Some(source)) = (self.received.get(key), self.source_of(key))
            else {
                continue;
            };
            let confirmed = confirmed_ms(source, quote.timestamp_ms, *confirmed);
            let symbol = key.split_once(':').map_or("", |(_, symbol)| symbol);
            if evaluate_freshness((symbol, source), confirmed, now) == Freshness::Stale {
                updates.insert(key.clone(), quote.with_freshness(Freshness::Stale));
            }
        }
        if updates.is_empty() {
            return;
        }
        for (key, quote) in &updates {
            self.known.insert(key.clone(), quote.clone());
        }
        self.book.apply(self.measured(updates, now));
    }

    /// The source behind an instrument key (`SLUG:SYMBOL`).
    fn source_of(&self, key: &str) -> Option<DataSource> {
        let slug = key.split(':').next()?;
        DataSource::ALL
            .into_iter()
            .find(|source| source.watchlist_slug() == slug)
    }

    // MARK: Ticks

    /// Publishes the latest tick of each product; the coordinator drains its channel on a
    /// short interval, so a busy feed becomes a few updates a second.
    pub fn receive(&mut self, ticks: Vec<Arrived>, now: i64) {
        let mut latest: HashMap<String, WatchlistQuote> = HashMap::new();
        let mut arrived: HashMap<String, i64> = HashMap::new();
        let mut heard: HashSet<DataSource> = HashSet::new();
        for Arrived { tick, at_ms } in ticks {
            let Some(key) = self.stream_products.get(&tick.source).and_then(|products| {
                products.get(&VenueSymbol::new(tick.source, &tick.product_id))
            }) else {
                continue;
            };
            let Some(mut quote) = self.since_poll(tick.source, key, tick.quote, now) else {
                continue;
            };
            if tick.source.ticks_lack_market_state() {
                // Until a recent poll says how the market stands, a tick is not shown: a price
                // taken for an open market's may fill a paper order.
                let Some((shut, _)) = self
                    .polled_states
                    .get(key)
                    .filter(|(_, at)| now - at <= self.config.stream_refresh_ms)
                else {
                    continue;
                };
                quote.market_closed = *shut;
            }
            if let Some(reference) = quote.previous_day_price {
                self.stream_references.insert(key.clone(), (reference, now));
            }
            arrived.insert(key.clone(), at_ms);
            latest.insert(
                key.clone(),
                WatchlistQuote::from_source((&tick.product_id, tick.source), &quote, now),
            );
            heard.insert(tick.source);
        }
        if latest.is_empty() {
            return;
        }
        for (key, quote) in &latest {
            self.received.insert(key.clone(), now);
            self.known.insert(key.clone(), quote.clone());
        }
        for source in heard {
            // Polls say how a source polled beside its socket fares: a tick is no answer to
            // them, and ends no backoff.
            if source.polls_beside_its_stream() {
                continue;
            }
            let state = self.sources.entry(source.into()).or_default();
            state.last_successful_quote_ms = Some(now);
            state.last_error = None;
            state.next_allowed_ms = i64::MIN;
        }
        self.book.apply(self.measured(latest, now));
        self.book.note_received(arrived);
    }
}

/// A stable order for listings: by source, a spot market before its perpetuals.
fn listing_order(listing: Listing) -> (u8, bool) {
    (
        source_order(listing.source),
        listing.market == Market::Perpetual,
    )
}

/// A stable order for sources, so rounds are deterministic.
fn source_order(source: DataSource) -> u8 {
    DataSource::ALL
        .iter()
        .position(|candidate| *candidate == source)
        .unwrap_or(usize::MAX) as u8
}

// MARK: Fetching

/// The most requests one source may spend in a round looking for the symbols a provider
/// refuses: enough for several delisted markets in a full batch, far below one request per
/// symbol. What it cannot isolate is reported as failed, not retried.
const ISOLATION_BUDGET: usize = 64;

/// Fetches a batch in provider-sized pages. When the provider rejects a page outright,
/// halves it until the bad symbols are found, so one delisted market does not blank the
/// list. A rate limit stops the round's remaining requests at once.
pub fn fetch(provider: &dyn QuoteProvider, listing: Listing, requests: &[QuoteRequest]) -> Outcome {
    let mut budget = ISOLATION_BUDGET;
    let mut merged = Outcome::default();
    let mut limited: Option<ProviderError> = None;
    for page in requests.chunks(provider.batch_size(listing).max(1)) {
        if let Some(failure) = &limited {
            merged.absorb(Outcome::failing(symbols(page), failure.clone()));
            continue;
        }
        let part = fetch_page(provider, listing, page, &mut budget);
        if part
            .failed
            .iter()
            .any(|(_, failure)| failure.is_rate_limited())
        {
            limited = Some(ProviderError::new(listing, ErrorKind::RateLimited));
        }
        merged.absorb(part);
    }
    merged
}

fn symbols(requests: &[QuoteRequest]) -> Vec<String> {
    requests
        .iter()
        .map(|request| request.symbol.as_str().to_owned())
        .collect()
}

/// One page: asks the provider; on a rejection, isolates the refused symbols.
fn fetch_page(
    provider: &dyn QuoteProvider,
    listing: Listing,
    requests: &[QuoteRequest],
    budget: &mut usize,
) -> Outcome {
    let outcome = bisect(provider, listing, requests, budget);
    // Every symbol of a page refused one by one is the page's fault, not theirs: a request
    // the provider will not take (a revoked key, a region, a changed endpoint) must back
    // the source off, not mark a whole library as unknown markets. Refusals that are the
    // provider's own word (`Outcome::complete`) stand.
    if requests.len() > 1
        && !outcome.complete
        && outcome.quotes.is_empty()
        && outcome.failed.is_empty()
        && outcome.rejected.len() == requests.len()
    {
        return Outcome::failing(
            symbols(requests),
            ProviderError::new(listing, ErrorKind::Unisolated),
        );
    }
    outcome
}

fn bisect(
    provider: &dyn QuoteProvider,
    listing: Listing,
    requests: &[QuoteRequest],
    budget: &mut usize,
) -> Outcome {
    match provider.quotes(listing, requests) {
        Ok(outcome) => outcome,
        Err(failure) if failure.kind.scope() == Scope::Symbol => {
            if requests.len() <= 1 {
                return Outcome {
                    rejected: requests
                        .iter()
                        .map(|request| request.symbol.as_str().to_owned())
                        .collect(),
                    ..Outcome::default()
                };
            }
            if *budget < 2 {
                return Outcome::failing(
                    symbols(requests),
                    ProviderError::new(listing, ErrorKind::Unisolated),
                );
            }
            *budget -= 2;
            let (first, second) = requests.split_at(requests.len() / 2);
            let mut merged = bisect(provider, listing, first, budget);
            // A rate limit in one half means the other half would meet it too.
            if merged
                .failed
                .iter()
                .any(|(_, failure)| failure.is_rate_limited())
            {
                merged.absorb(Outcome::failing(
                    symbols(second),
                    ProviderError::new(listing, ErrorKind::RateLimited),
                ));
            } else {
                merged.absorb(bisect(provider, listing, second, budget));
            }
            merged
        }
        Err(failure) => Outcome::failing(symbols(requests), failure),
    }
}

/// Asks a batch [`Engine::claim_formulas`] handed out and takes in the answer. The engine lock
/// is not held across the requests.
pub fn fetch_claimed(
    engine: &Mutex<Engine>,
    provider: &dyn QuoteProvider,
    planned: &Planned,
    now: &dyn Fn() -> i64,
) {
    let requests: Vec<QuoteRequest> = planned
        .requests
        .iter()
        .map(|(_, request)| request.clone())
        .collect();
    let asked_ms = now();
    let outcome = fetch(provider, planned.listing, &requests);
    lock(engine).apply(planned, &outcome, asked_ms, now());
}

/// One full round against a shared engine: look up missing DEX networks, plan, fetch every
/// due source in parallel, apply. The engine lock is never held across network calls.
pub fn poll(engine: &Mutex<Engine>, provider: &dyn QuoteProvider, now: &(dyn Fn() -> i64 + Sync)) {
    let missing = lock(engine).missing_chains();
    for instrument in missing {
        let chain = provider.resolve_chain(instrument.source, &instrument.symbol);
        lock(engine).set_chain(&instrument, chain);
    }

    fetch_round(engine, provider, now);
}

/// The prices of every source that is due, fetched in parallel and applied.
fn fetch_round(
    engine: &Mutex<Engine>,
    provider: &dyn QuoteProvider,
    now: &(dyn Fn() -> i64 + Sync),
) {
    let plan = lock(engine).plan(now());
    if plan.is_empty() {
        return;
    }
    let outcomes: Vec<(Outcome, i64)> = std::thread::scope(|scope| {
        let handles: Vec<_> = plan
            .iter()
            .map(|planned| {
                let requests: Vec<QuoteRequest> = planned
                    .requests
                    .iter()
                    .map(|(_, request)| request.clone())
                    .collect();
                // Each source's own time: the round takes as long as its slowest.
                scope.spawn(move || {
                    let asked_ms = now();
                    (fetch(provider, planned.listing, &requests), asked_ms)
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&plan)
            .map(|(handle, planned)| {
                handle.join().unwrap_or_else(|_| {
                    let failed = Outcome::failing(
                        planned
                            .requests
                            .iter()
                            .map(|(_, request)| request.symbol.as_str().to_owned())
                            .collect(),
                        ProviderError::interrupted(planned.listing),
                    );
                    (failed, now())
                })
            })
            .collect()
    });

    let received_at = now();
    let mut guard = lock(engine);
    for (planned, (outcome, asked_ms)) in plan.iter().zip(&outcomes) {
        guard.apply(planned, outcome, *asked_ms, received_at);
    }
}

/// One look-up of a market's previous daily close, as the coordinator runs it on the source's own
/// lane: the candles are read with no lock held, so a slow endpoint holds nothing else back. A
/// look-up that fails is recorded as none and asked again after `Config::reference_retry_ms`.
pub fn look_up_reference(
    engine: &Mutex<Engine>,
    provider: &dyn QuoteProvider,
    instrument: &InstrumentId,
    asked_at: i64,
) {
    let price = provider.day_reference(instrument, asked_at).ok().flatten();
    lock(engine).set_reference(instrument, price, asked_at);
}

#[cfg(test)]
mod tests {
    use super::super::provider::LiveProvider;
    use super::*;
    use crate::model::watchlist::quote::{ChangeBasis, Freshness};
    use degenview_market::ports::fakes::Rig;
    use degenview_market::ports::http;
    use degenview_market::venues::Venues;
    use degenview_market_core::calendar::parse_iso8601;
    use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
    use std::sync::Arc;

    /// Answers from a table and records every call. What a source can do, and how many markets
    /// its calls carry, are those of the real venues built on fake ports.
    struct FakeProvider {
        venues: Venues,
        prices: Mutex<HashMap<String, f64>>,
        reject: Mutex<HashSet<String>>,
        failure: Mutex<Option<ProviderError>>,
        /// A request holding any of these symbols fails as a page, not as a symbol.
        page_fails: Mutex<HashSet<String>>,
        /// These symbols fail while their page's others answer, as a formula's do.
        symbol_fails: Mutex<HashSet<String>>,
        /// Every request is refused as if it named an unknown symbol.
        reject_all: Mutex<bool>,
        /// From this many requests on, the provider answers with a rate limit.
        limit_after: Mutex<Option<usize>>,
        calls: Mutex<Vec<(DataSource, Vec<String>)>>,
        chains: Mutex<HashMap<String, String>>,
        /// Answers carry no price a day ago, as Kraken's REST ticker does not.
        without_reference: Mutex<bool>,
        /// The next answer is of prices the venue kept, not asked for.
        provisional: Mutex<bool>,
        /// How many markets one call carries; the real venue's own when not set.
        batch: Mutex<Option<usize>>,
        /// The time a price is of, for a provider whose answers say (a kept reading's).
        stamps: Mutex<HashMap<String, i64>>,
        /// The previous UTC day's close of each market that has one.
        references: Mutex<HashMap<String, f64>>,
        /// The markets asked for a reference, in order.
        reference_calls: Mutex<Vec<String>>,
    }

    impl FakeProvider {
        fn new() -> Self {
            Self::over(&Rig::new())
        }

        /// A provider whose venues run on `rig`: what the rig holds (Alpaca's keys, for one)
        /// decides how each source is priced, and may change under it afterwards.
        fn over(rig: &Rig) -> Self {
            Self {
                venues: Venues::new(&rig.context()),
                prices: Mutex::default(),
                reject: Mutex::default(),
                failure: Mutex::default(),
                page_fails: Mutex::default(),
                symbol_fails: Mutex::default(),
                reject_all: Mutex::default(),
                limit_after: Mutex::default(),
                calls: Mutex::default(),
                chains: Mutex::default(),
                without_reference: Mutex::default(),
                provisional: Mutex::default(),
                batch: Mutex::default(),
                stamps: Mutex::default(),
                references: Mutex::default(),
                reference_calls: Mutex::default(),
            }
        }

        fn price(&self, symbol: &str, price: f64) {
            self.prices.lock().unwrap().insert(symbol.to_owned(), price);
        }
        /// The price of `symbol` is the market's of `time_ms`, whenever it is asked for.
        fn stamp(&self, symbol: &str, time_ms: i64) {
            self.stamps
                .lock()
                .unwrap()
                .insert(symbol.to_owned(), time_ms);
        }
        fn calls(&self) -> Vec<(DataSource, Vec<String>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl QuoteProvider for FakeProvider {
        fn supply(&self, listing: Listing) -> Supply {
            Supply::of(self.venues.venue(listing.source), listing.market)
        }

        fn named_only(&self, source: DataSource) -> bool {
            self.venues
                .venue(source)
                .quote_stream()
                .is_some_and(|stream| stream.named_only())
        }

        fn quotes(
            &self,
            listing: Listing,
            requests: &[QuoteRequest],
        ) -> Result<Outcome, ProviderError> {
            let mut symbols: Vec<String> = requests
                .iter()
                .map(|r| r.symbol.as_str().to_owned())
                .collect();
            symbols.sort();
            let made = {
                let mut calls = self.calls.lock().unwrap();
                calls.push((listing.source, symbols));
                calls.len()
            };
            if let Some(failure) = self.failure.lock().unwrap().clone() {
                return Err(failure);
            }
            if self
                .limit_after
                .lock()
                .unwrap()
                .is_some_and(|after| made > after)
            {
                return Err(ProviderError::new(listing, ErrorKind::RateLimited));
            }
            if self
                .page_fails
                .lock()
                .unwrap()
                .iter()
                .any(|symbol| requests.iter().any(|r| r.symbol.as_str() == symbol))
            {
                return Err(ProviderError::refused(listing, "page failed"));
            }
            if *self.reject_all.lock().unwrap() {
                return Err(ProviderError::new(listing, ErrorKind::UnknownSymbol));
            }
            let rejects = self.reject.lock().unwrap();
            if requests.iter().any(|r| rejects.contains(r.symbol.as_str())) {
                return Err(ProviderError::new(listing, ErrorKind::UnknownSymbol));
            }
            let prices = self.prices.lock().unwrap();
            let failing: Vec<String> = requests
                .iter()
                .map(|r| r.symbol.as_str().to_owned())
                .filter(|symbol| self.symbol_fails.lock().unwrap().contains(symbol))
                .collect();
            let mut outcome = Outcome::from_quotes(
                requests
                    .iter()
                    .filter_map(|r| {
                        prices.get(r.symbol.as_str()).map(|price| {
                            (
                                r.symbol.as_str().to_owned(),
                                SourceQuote {
                                    price: *price,
                                    previous_day_price: (!*self.without_reference.lock().unwrap())
                                        .then_some(*price / 2.0),
                                    timestamp_ms: self
                                        .stamps
                                        .lock()
                                        .unwrap()
                                        .get(r.symbol.as_str())
                                        .copied(),
                                    ..SourceQuote::default()
                                },
                            )
                        })
                    })
                    .collect(),
            );
            if !failing.is_empty() {
                outcome.quotes.retain(|symbol, _| !failing.contains(symbol));
                outcome
                    .failed
                    .push((failing, ProviderError::refused(listing, "no answer")));
            }
            outcome.provisional = std::mem::take(&mut *self.provisional.lock().unwrap());
            Ok(outcome)
        }

        fn batch_size(&self, listing: Listing) -> usize {
            self.batch.lock().unwrap().unwrap_or_else(|| {
                self.venues
                    .venue(listing.source)
                    .quotes()
                    .map_or(0, |venue| venue.batch_size(listing.market))
            })
        }

        fn resolve_chain(&self, _: DataSource, address: &str) -> Option<String> {
            self.chains.lock().unwrap().get(address).cloned()
        }

        fn day_reference(
            &self,
            instrument: &InstrumentId,
            _: i64,
        ) -> Result<Option<f64>, ProviderError> {
            self.reference_calls
                .lock()
                .unwrap()
                .push(instrument.symbol.clone());
            Ok(self
                .references
                .lock()
                .unwrap()
                .get(&instrument.symbol)
                .copied())
        }
    }

    fn tick(product_id: &str, price: f64, open_24h: Option<f64>) -> StreamTick {
        StreamTick {
            source: DataSource::Coinbase,
            product_id: product_id.to_owned(),
            quote: SourceQuote {
                price,
                previous_day_price: open_24h,
                ..SourceQuote::default()
            },
        }
    }

    fn id(source: DataSource, symbol: &str) -> InstrumentId {
        InstrumentId::new(source, symbol)
    }

    fn setup() -> (Arc<Mutex<Engine>>, WatchlistQuoteBook, Arc<FakeProvider>) {
        let book = WatchlistQuoteBook::default();
        let provider = Arc::new(FakeProvider::new());
        let engine = Arc::new(Mutex::new(Engine::new(
            book.clone(),
            Config::default(),
            provider.as_ref(),
        )));
        (engine, book, provider)
    }

    /// Like [`setup`], with Alpaca's keys saved: its socket is then usable, and the watchlist
    /// streams only the row each sidebar has selected.
    fn keyed_setup() -> (Arc<Mutex<Engine>>, WatchlistQuoteBook, Arc<FakeProvider>) {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        let book = WatchlistQuoteBook::default();
        let provider = Arc::new(FakeProvider::over(&rig));
        let engine = Arc::new(Mutex::new(Engine::new(
            book.clone(),
            Config::default(),
            provider.as_ref(),
        )));
        (engine, book, provider)
    }

    impl Engine {
        /// Ticks taken in as they arrived.
        fn receive_ticks(&mut self, ticks: Vec<StreamTick>, now: i64) {
            let arrived = |tick| Arrived { tick, at_ms: now };
            self.receive(ticks.into_iter().map(arrived).collect(), now);
        }
    }

    fn round(engine: &Mutex<Engine>, provider: &FakeProvider, now: i64) {
        poll(engine, provider, &|| now);
    }

    fn last(book: &WatchlistQuoteBook, instrument: &InstrumentId) -> Option<f64> {
        book.get(instrument).and_then(|quote| quote.last)
    }

    const T0: i64 = 1_700_000_000_000;

    #[test]
    fn a_price_the_venue_only_kept_is_asked_for_again_at_the_next_round() {
        let (engine, _book, provider) = setup();
        let total = id(DataSource::CryptoCap, "TOTAL");
        provider.price("TOTAL", 1.68e12);
        *lock(&provider.provisional) = true;
        lock(&engine).update(1, vec![total], true, T0);
        round(&engine, &provider, T0);
        // Seconds later, well inside the venue's interval; then the interval holds again.
        round(&engine, &provider, T0 + 5_000);
        assert_eq!(provider.calls().len(), 2);
        round(&engine, &provider, T0 + 10_000);
        assert_eq!(provider.calls().len(), 2);
    }

    #[test]
    fn formulas_are_asked_outside_the_round_and_fail_alone() {
        let (engine, book, provider) = setup();
        let fine = id(DataSource::Formula, "BINANCE:ETHUSDT/BINANCE:BTCUSDT");
        let broken = id(DataSource::Formula, "OANDA:EUR_USD*2");
        let slow = id(DataSource::Formula, "KRAKEN:BTC/USD/2");
        provider.price(&fine.symbol, 0.5);
        provider.price(&slow.symbol, 9.0);
        provider
            .symbol_fails
            .lock()
            .unwrap()
            .insert(broken.symbol.clone());
        provider.price("BTCUSDT", 100.0);
        let plain = id(DataSource::Binance, "BTCUSDT");
        let all = vec![plain.clone(), fine.clone(), broken.clone(), slow.clone()];
        lock(&engine).update(1, all, true, T0);

        // The round that everything else waits on asks for no formula.
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 1);

        let batches = lock(&engine).claim_formulas(T0);
        assert_eq!(batches.len(), 2, "the paced one apart: {batches:?}");
        assert!(lock(&engine).claim_formulas(T0).is_empty(), "already out");
        for planned in &batches {
            fetch_claimed(&engine, provider.as_ref(), planned, &|| T0);
        }
        assert_eq!(last(&book, &fine), Some(0.5));
        assert_eq!(last(&book, &slow), Some(9.0));

        // The good ones keep their pace while the failing one waits longer each time.
        let mut asked = Vec::new();
        for turn in 1..=8 {
            let now = T0 + turn * 10_000;
            lock(&engine).update(1, vec![fine.clone(), broken.clone()], true, now);
            let batches = lock(&engine).claim_formulas(now);
            for planned in batches {
                asked.extend(
                    planned
                        .requests
                        .iter()
                        .map(|(_, r)| r.symbol.as_str().to_owned()),
                );
                fetch_claimed(&engine, provider.as_ref(), &planned, &|| now);
            }
        }
        let times = |symbol: &str| asked.iter().filter(|asked| *asked == symbol).count();
        assert_eq!(times(&fine.symbol), 8);
        assert!(times(&broken.symbol) < 5, "{}", times(&broken.symbol));
    }

    #[test]
    fn one_batched_request_per_source_merging_every_window_and_list() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        provider.price("ETHUSDT", 50.0);
        provider.price("bitcoin", 7.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        let eth = id(DataSource::Binance, "ETHUSDT");
        let gecko = id(DataSource::CoinGecko, "bitcoin");
        // Two windows both show BTC; one also shows ETH and a CoinGecko coin.
        lock(&engine).update(1, vec![btc.clone(), eth.clone()], true, T0);
        lock(&engine).update(
            2,
            vec![id(DataSource::Binance, "btcusdt"), gecko.clone()],
            true,
            T0,
        );

        round(&engine, &provider, T0);
        // Sources are fetched in parallel, so the order they reach the provider is not fixed.
        let mut calls = provider.calls();
        calls.sort_by_key(|(source, _)| source_order(*source));
        assert_eq!(calls.len(), 2, "one request per source: {calls:?}");
        assert_eq!(
            calls[0],
            (
                DataSource::Binance,
                vec!["BTCUSDT".into(), "ETHUSDT".into()]
            )
        );
        assert_eq!(calls[1], (DataSource::CoinGecko, vec!["bitcoin".into()]));
        assert_eq!(last(&book, &btc), Some(100.0));
        assert_eq!(last(&book, &gecko), Some(7.0));
        assert_eq!(lock(&engine).subscriber_count(&btc), 2);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.freshness, Freshness::Live);
        assert_eq!(
            quote.change_percent,
            Some(100.0),
            "price/previous-1 with previous = price/2"
        );
    }

    /// The real venues on the fake ports, asked as the engine's provider.
    struct Venue(Rig);

    impl Venue {
        fn answering(fragment: &str, body: &str) -> Self {
            let rig = Rig::new();
            rig.http.on(fragment, body);
            Self(rig)
        }

        fn failing(fragment: &str, error: http::Error) -> Self {
            let rig = Rig::new();
            rig.http.fail(fragment, error);
            Self(rig)
        }

        /// One round of the engine against the venues.
        fn round(&self, engine: &Mutex<Engine>, now: i64) {
            let venues = Venues::new(&self.0.context());
            poll(engine, &LiveProvider::over(&venues, |_, _| {}), &|| now);
        }
    }

    const FUTURES_LIST: &str = "/ticker/24hr";

    #[test]
    fn a_delisted_perpetual_asked_by_name_is_unknown_and_does_not_back_its_market_off() {
        let (engine, book, _) = setup();
        let gone = id(DataSource::Binance, "OMGUSDT.P");
        lock(&engine).update(1, vec![gone.clone()], true, T0);
        // What the futures API answers, with HTTP 200, for a contract that has settled.
        Venue::answering(FUTURES_LIST, "{}").round(&engine, T0);
        assert_eq!(book.get(&gone).unwrap().freshness, Freshness::Unavailable);
        assert_eq!(lock(&engine).provider_health()[0].last_error, None);
    }

    #[test]
    fn perpetuals_the_whole_list_lacks_are_unknown_even_when_none_asked_is_listed() {
        let (engine, book, _) = setup();
        let gone = [
            id(DataSource::Binance, "OMGUSDT.P"),
            id(DataSource::Binance, "WAVESUSDT.P"),
        ];
        lock(&engine).update(1, gone.to_vec(), true, T0);

        Venue::answering(FUTURES_LIST, r#"[{"symbol":"BTCUSDT","lastPrice":"1"}]"#)
            .round(&engine, T0);

        for instrument in &gone {
            let quote = book.get(instrument).unwrap();
            assert_eq!(quote.freshness, Freshness::Unavailable);
            assert_eq!(
                quote.note.as_deref(),
                Some("The provider doesn't know this market")
            );
        }
        assert_eq!(lock(&engine).provider_health()[0].last_error, None);
    }

    #[test]
    fn an_empty_futures_list_is_a_failure_and_names_no_market_unknown() {
        let (engine, book, _) = setup();
        let held = [
            id(DataSource::Binance, "BTCUSDT.P"),
            id(DataSource::Binance, "ETHUSDT.P"),
        ];
        lock(&engine).update(1, held.to_vec(), true, T0);

        Venue::answering(FUTURES_LIST, "[]").round(&engine, T0);

        assert_eq!(
            lock(&engine).provider_health()[0].last_error.as_deref(),
            Some("Binance perp sent an answer DegenView could not read")
        );
        assert_ne!(
            book.get(&held[0]).and_then(|quote| quote.note).as_deref(),
            Some("The provider doesn't know this market")
        );
    }

    #[test]
    fn a_perpetual_refused_by_name_is_unknown_and_does_not_back_its_market_off() {
        let (engine, book, _) = setup();
        let gone = id(DataSource::Binance, "GONEUSDT.P");
        lock(&engine).update(1, vec![gone.clone()], true, T0);
        Venue::failing(FUTURES_LIST, http::Error::Status(400)).round(&engine, T0);
        assert_eq!(book.get(&gone).unwrap().freshness, Freshness::Unavailable);
        assert_eq!(lock(&engine).provider_health()[0].last_error, None);
    }

    #[test]
    fn a_perpetual_missing_from_the_complete_list_is_unknown_even_when_asked_alone() {
        let (engine, book, _) = setup();
        let gone = id(DataSource::Binance, "GONEUSDT.P");
        lock(&engine).update(1, vec![gone.clone()], true, T0);
        Venue::answering(FUTURES_LIST, r#"[{"symbol":"BTCUSDT","lastPrice":"1"}]"#)
            .round(&engine, T0);
        assert_eq!(book.get(&gone).unwrap().freshness, Freshness::Unavailable);
        assert_eq!(lock(&engine).provider_health()[0].last_error, None);
    }

    #[test]
    fn a_perpetual_is_asked_for_apart_from_spot_and_fails_alone() {
        let book = WatchlistQuoteBook::default();
        let config = Config {
            failure_backoff: (600.0, 600.0),
            ..Config::default()
        };
        let provider = Arc::new(FakeProvider::new());
        let engine = Arc::new(Mutex::new(Engine::new(
            book.clone(),
            config,
            provider.as_ref(),
        )));
        provider.price("BTCUSDT", 100.0);
        provider.price("BTCUSDT.P", 101.0);
        provider
            .page_fails
            .lock()
            .unwrap()
            .insert("BTCUSDT.P".to_owned());
        let spot = id(DataSource::Binance, "BTCUSDT");
        let perp = id(DataSource::Binance, "BTCUSDT.P");
        lock(&engine).update(1, vec![spot.clone(), perp.clone()], true, T0);

        round(&engine, &provider, T0);
        let mut calls = provider.calls();
        calls.sort_by_key(|(_, symbols)| symbols.clone());
        assert_eq!(
            calls,
            [
                (DataSource::Binance, vec!["BTCUSDT".into()]),
                (DataSource::Binance, vec!["BTCUSDT.P".into()]),
            ]
        );
        assert_eq!(last(&book, &spot), Some(100.0));
        assert_eq!(last(&book, &perp), None);

        // Health is per listing, so the failing API is named and spot reads as healthy.
        let health: Vec<(Market, bool)> = lock(&engine)
            .provider_health()
            .into_iter()
            .map(|health| (health.market, health.last_error.is_some()))
            .collect();
        assert_eq!(health, [(Market::Spot, false), (Market::Perpetual, true)]);

        // Only the perpetual's API backs off: spot is asked again at its own interval.
        let again = T0 + refresh_interval_secs(DataSource::Binance) as i64 * 1_000;
        let planned = lock(&engine).plan(again);
        let listings: Vec<Listing> = planned.iter().map(|planned| planned.listing).collect();
        assert_eq!(listings, [Listing::from(DataSource::Binance)]);
    }

    #[test]
    fn nothing_is_requested_while_no_sidebar_is_visible() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], false, T0);
        round(&engine, &provider, T0);
        assert!(provider.calls().is_empty());
        assert!(!lock(&engine).has_subscriptions());

        // Becoming visible starts polling; hiding again keeps the last prices in the book.
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 1);
        lock(&engine).update(1, vec![btc.clone()], false, T0 + 1_000);
        round(&engine, &provider, T0 + 60_000);
        assert_eq!(provider.calls().len(), 1);
        assert_eq!(last(&book, &btc), Some(100.0));

        lock(&engine).release(1, T0 + 2_000);
        assert!(lock(&engine).wanted().is_empty());
    }

    #[test]
    fn a_sidebar_that_stops_drawing_lapses_and_wakes_when_it_draws_again() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update_leased(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 1);

        // Drawing every frame renews the lease however long it goes on.
        for step in 1..=10 {
            let at = T0 + step * 1_000;
            lock(&engine).update_leased(1, vec![btc.clone()], true, at);
            assert!(!lock(&engine).expire_leases(at));
        }
        assert!(lock(&engine).has_subscriptions());

        // Half way to lapsing the loop asks the UI to draw; a covered window will not.
        let last_draw = T0 + 10_000;
        assert!(!lock(&engine).lease_aging(last_draw + 1_000));
        assert!(lock(&engine).lease_aging(last_draw + SIDEBAR_LEASE_MS / 2 + 1));
        assert!(lock(&engine).expire_leases(last_draw + SIDEBAR_LEASE_MS + 1));
        assert!(!lock(&engine).has_subscriptions());
        assert!(!lock(&engine).lease_aging(last_draw + SIDEBAR_LEASE_MS + 2));
        let calls = provider.calls().len();
        round(&engine, &provider, last_draw + 60_000);
        assert_eq!(
            provider.calls().len(),
            calls,
            "a lapsed sidebar polls nothing"
        );
        assert_eq!(
            last(&book, &btc),
            Some(100.0),
            "its prices stay in the book"
        );

        // Drawing again wakes it.
        lock(&engine).update_leased(1, vec![btc.clone()], true, last_draw + 61_000);
        assert!(lock(&engine).has_subscriptions());
        round(&engine, &provider, last_draw + 61_000);
        assert_eq!(provider.calls().len(), calls + 1);
    }

    #[test]
    fn demand_that_is_not_leased_never_lapses() {
        let (engine, _book, _provider) = setup();
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc], true, T0);
        assert!(!lock(&engine).expire_leases(T0 + 10 * SIDEBAR_LEASE_MS));
        assert!(lock(&engine).has_subscriptions());
    }

    #[test]
    fn each_source_refreshes_at_its_own_interval() {
        let (engine, _book, provider) = setup();
        provider.price("BTCUSDT", 1.0);
        provider.price("bitcoin", 1.0);
        lock(&engine).update(
            1,
            vec![
                id(DataSource::Binance, "BTCUSDT"),
                id(DataSource::CoinGecko, "bitcoin"),
            ],
            true,
            T0,
        );
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 2);
        // 5 s later Binance is due again (5 s source), CoinGecko (30 s) is not.
        round(&engine, &provider, T0 + 5_000);
        let calls = provider.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[2].0, DataSource::Binance);
        round(&engine, &provider, T0 + 30_000);
        assert!(
            provider
                .calls()
                .iter()
                .any(|(s, _)| *s == DataSource::CoinGecko)
        );
        assert_eq!(
            provider
                .calls()
                .iter()
                .filter(|(s, _)| *s == DataSource::CoinGecko)
                .count(),
            2
        );
    }

    /// Two sources of one round: the answer of one comes at once, the other's ten seconds later,
    /// by a clock the slow one moves.
    #[test]
    fn a_price_is_as_old_as_its_own_request_whatever_the_round_waits_for() {
        use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
        struct Uneven<'a> {
            prices: &'a FakeProvider,
            clock: &'a AtomicI64,
            fast_asked: AtomicBool,
        }
        impl QuoteProvider for Uneven<'_> {
            fn supply(&self, _: Listing) -> Supply {
                Supply::Polled
            }
            fn quotes(
                &self,
                listing: Listing,
                requests: &[QuoteRequest],
            ) -> Result<Outcome, ProviderError> {
                if listing.source == DataSource::CoinGecko {
                    crate::service::work_queue::wait_until("the fast one was not asked", || {
                        self.fast_asked.load(Ordering::Acquire)
                    });
                    self.clock.fetch_add(10_000, Ordering::AcqRel);
                } else {
                    self.fast_asked.store(true, Ordering::Release);
                }
                self.prices.quotes(listing, requests)
            }
            fn batch_size(&self, _: Listing) -> usize {
                usize::MAX
            }
            fn resolve_chain(&self, _: DataSource, _: &str) -> Option<String> {
                None
            }
        }
        let (engine, book, prices) = setup();
        prices.price("bitcoin", 1.0);
        prices.price("AAPL", 2.0);
        let clock = AtomicI64::new(T0);
        let provider = Uneven {
            prices: &prices,
            clock: &clock,
            fast_asked: AtomicBool::new(false),
        };
        let slow = id(DataSource::CoinGecko, "bitcoin");
        let fast = id(DataSource::Yahoo, "AAPL");
        lock(&engine).refresh_supplies(&provider, T0);
        lock(&engine).update(1, vec![slow.clone(), fast.clone()], true, T0);
        poll(&engine, &provider, &|| clock.load(Ordering::Acquire));
        assert_eq!(last(&book, &fast), Some(2.0));
        assert_eq!(clock.load(Ordering::Acquire), T0 + 10_000);
        for market in [&slow, &fast] {
            assert_eq!(book.received_ms(market), Some(T0), "{market:?}");
        }
    }

    #[test]
    fn a_tick_is_as_old_as_its_arrival_whenever_it_is_taken_in() {
        let (engine, book, _provider) = setup();
        let market = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![market.clone()], true, T0);
        let arrived = Arrived {
            tick: tick("BTC-USD", 120.0, None),
            at_ms: T0 + 1_000,
        };
        lock(&engine).receive(vec![arrived], T0 + 12_000);
        assert_eq!(last(&book, &market), Some(120.0));
        assert_eq!(book.received_ms(&market), Some(T0 + 1_000));
    }

    #[test]
    fn a_market_added_between_rounds_is_asked_at_once_and_alone() {
        let (engine, book, provider) = setup();
        provider.price("bitcoin", 1.0);
        provider.price("ethereum", 2.0);
        let bitcoin = id(DataSource::CoinGecko, "bitcoin");
        let ethereum = id(DataSource::CoinGecko, "ethereum");
        lock(&engine).update(1, vec![bitcoin.clone()], true, T0);
        round(&engine, &provider, T0);
        lock(&engine).update(1, vec![bitcoin, ethereum.clone()], true, T0 + 5_000);
        round(&engine, &provider, T0 + 5_000);
        let calls = provider.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1],
            (DataSource::CoinGecko, vec!["ethereum".to_owned()])
        );
        assert_eq!(last(&book, &ethereum), Some(2.0));
        // Once asked, it waits for the source's own round, which kept its time.
        round(&engine, &provider, T0 + 10_000);
        assert_eq!(provider.calls().len(), 2);
        round(&engine, &provider, T0 + 30_000);
        let calls = provider.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[2].1.len(), 2);
    }

    #[test]
    fn markets_whose_new_price_is_waited_for_are_asked_once_and_together() {
        let (engine, book, provider) = setup();
        let ids = ["bitcoin", "ethereum", "solana"].map(|name| id(DataSource::CoinGecko, name));
        provider.price("bitcoin", 1.0);
        provider.price("ethereum", 2.0);
        lock(&engine).update(1, ids.to_vec(), true, T0);
        round(&engine, &provider, T0);

        // The source is not due for 30 seconds. One of the two has no price.
        lock(&engine).press(2, ids[1..].to_vec(), T0 + 6_000);
        round(&engine, &provider, T0 + 10_000);
        round(&engine, &provider, T0 + 15_000);
        let calls = provider.calls();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[1].1, ["ethereum", "solana"]);
        assert_eq!(book.received_ms(&ids[1]), Some(T0 + 10_000));
        assert_eq!(book.unanswered_ms(&ids[2]), Some(T0 + 10_000));
        assert_eq!(book.received_ms(&ids[2]), None);
    }

    #[test]
    fn a_quiet_streamed_market_is_asked_for_when_its_new_price_is_waited_for() {
        let (engine, book, provider) = setup();
        provider.price("BTC-USD", 100.0);
        let market = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![market.clone()], true, T0);
        lock(&engine).receive_ticks(vec![tick("BTC-USD", 99.0, None)], T0 + 1_000);
        round(&engine, &provider, T0 + 10_000);
        assert!(provider.calls().is_empty(), "its socket has it");

        lock(&engine).press(2, vec![market.clone()], T0 + 12_000);
        round(&engine, &provider, T0 + 15_000);
        assert_eq!(provider.calls().len(), 1);
        assert_eq!(book.received_ms(&market), Some(T0 + 15_000));
    }

    #[test]
    fn a_market_added_while_its_source_backs_off_waits_for_it() {
        let (engine, _book, provider) = setup();
        provider.price("ethereum", 2.0);
        *provider.failure.lock().unwrap() = Some(ProviderError::new(
            DataSource::CoinGecko,
            ErrorKind::RateLimited,
        ));
        lock(&engine).update(1, vec![id(DataSource::CoinGecko, "bitcoin")], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 1);
        *provider.failure.lock().unwrap() = None;
        lock(&engine).update(
            1,
            vec![
                id(DataSource::CoinGecko, "bitcoin"),
                id(DataSource::CoinGecko, "ethereum"),
            ],
            true,
            T0 + 1_000,
        );
        round(&engine, &provider, T0 + 1_000);
        assert_eq!(provider.calls().len(), 1);
    }

    /// `count` Binance markets `S000USDT`.., all priced, subscribed by window 1.
    fn many_binance(
        engine: &Arc<Mutex<Engine>>,
        provider: &FakeProvider,
        count: usize,
    ) -> Vec<InstrumentId> {
        let markets: Vec<InstrumentId> = (0..count)
            .map(|index| id(DataSource::Binance, &format!("S{index:03}USDT")))
            .collect();
        for market in &markets {
            provider.price(&market.symbol, 10.0);
        }
        lock(engine).update(1, markets.clone(), true, T0);
        markets
    }

    #[test]
    fn a_page_is_as_big_as_the_provider_says_a_call_carries() {
        let (engine, book, provider) = setup();
        *provider.batch.lock().unwrap() = Some(3);
        let markets = many_binance(&engine, &provider, 7);
        round(&engine, &provider, T0);
        let mut pages: Vec<usize> = provider
            .calls()
            .into_iter()
            .map(|(_, symbols)| symbols.len())
            .collect();
        pages.sort_unstable();
        assert_eq!(pages, [1, 3, 3]);
        assert!(
            markets
                .iter()
                .all(|market| last(&book, market) == Some(10.0))
        );
    }

    #[test]
    fn only_a_source_whose_markets_are_pools_has_networks_to_look_up() {
        let (engine, _, _) = setup();
        let pool = id(DataSource::DexScreener, "0xabc");
        let pairs = [
            id(DataSource::Binance, "BTCUSDT"),
            id(DataSource::Kraken, "XBT/USD"),
            pool.clone(),
        ];
        lock(&engine).update(1, pairs.to_vec(), true, T0);
        assert_eq!(lock(&engine).missing_chains(), [pool]);
    }

    #[test]
    fn a_failed_page_keeps_the_prices_of_the_pages_that_answered() {
        let (engine, book, provider) = setup();
        let markets = many_binance(&engine, &provider, 250);
        // Three pages of 100/100/50; the middle one fails.
        provider
            .page_fails
            .lock()
            .unwrap()
            .insert("S150USDT".into());
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 3, "every page is asked");
        assert_eq!(book.get(&markets[0]).unwrap().freshness, Freshness::Live);
        assert_eq!(book.get(&markets[249]).unwrap().freshness, Freshness::Live);
        let failed = book.get(&markets[150]).unwrap();
        assert_eq!(failed.freshness, Freshness::Unavailable);
        assert_eq!(failed.note.as_deref(), Some("Binance error: page failed"));
        let health = lock(&engine).provider_health();
        let binance = health
            .iter()
            .find(|health| health.source == DataSource::Binance)
            .unwrap();
        assert_eq!(
            binance.last_error.as_deref(),
            Some("Binance error: page failed")
        );
        assert_eq!(
            binance.last_successful_quote_ms,
            Some(T0),
            "a page answered"
        );
        assert!(binance.retry_at_ms.is_some(), "the source still backs off");
    }

    #[test]
    fn a_rate_limit_stops_the_rest_of_the_round() {
        let (engine, book, provider) = setup();
        let markets = many_binance(&engine, &provider, 250);
        *provider.limit_after.lock().unwrap() = Some(1);
        round(&engine, &provider, T0);
        assert_eq!(provider.calls().len(), 2, "no request after the 429");
        assert_eq!(book.get(&markets[0]).unwrap().freshness, Freshness::Live);
        assert_eq!(
            book.get(&markets[249]).unwrap().note.as_deref(),
            Some("Rate limited by the provider")
        );
        let health = lock(&engine).provider_health();
        let binance = health
            .iter()
            .find(|health| health.source == DataSource::Binance)
            .unwrap();
        assert_eq!(binance.retry_at_ms, Some(T0 + 15_000), "rate-limit backoff");
    }

    #[test]
    fn a_batch_the_provider_refuses_whole_is_a_source_failure_not_a_search() {
        let (engine, book, provider) = setup();
        let markets = many_binance(&engine, &provider, 100);
        *provider.reject_all.lock().unwrap() = true;
        round(&engine, &provider, T0);
        assert!(
            provider.calls().len() <= ISOLATION_BUDGET + 1,
            "{} requests for one batch",
            provider.calls().len()
        );
        let health = lock(&engine).provider_health();
        let binance = health
            .iter()
            .find(|health| health.source == DataSource::Binance)
            .unwrap();
        assert_eq!(
            binance.last_error.as_deref(),
            Some("Binance refused the request, and the markets at fault could not be singled out")
        );
        assert!(
            binance.retry_at_ms.is_some(),
            "backed off, not retried at once"
        );
        assert!(
            !book.get(&markets[0]).unwrap().freshness.is_current(),
            "nothing reads live"
        );
        let before = provider.calls().len();
        round(&engine, &provider, T0 + 1_000);
        assert_eq!(provider.calls().len(), before, "the backoff holds");
    }

    #[test]
    fn only_an_unknown_symbol_is_searched_for_every_other_failure_backs_the_source_off() {
        use degenview_market::ports::http;
        for kind in [
            ErrorKind::Unauthorized,
            ErrorKind::Blocked,
            ErrorKind::Transport(http::Error::Status(500)),
            ErrorKind::Malformed("expected a ticker list".to_owned()),
            ErrorKind::Refused(Some("System is busy".to_owned())),
        ] {
            let (engine, book, provider) = setup();
            let failure = ProviderError::new(DataSource::Binance, kind.clone());
            *provider.failure.lock().unwrap() = Some(failure.clone());
            let markets = many_binance(&engine, &provider, 16);
            round(&engine, &provider, T0);
            assert_eq!(provider.calls().len(), 1, "{kind:?}: no halving");
            let health = lock(&engine).provider_health();
            let binance = health
                .iter()
                .find(|health| health.source == DataSource::Binance)
                .unwrap();
            assert_eq!(
                binance.last_error,
                Some(quote_message(&failure)),
                "{kind:?}"
            );
            assert!(binance.retry_at_ms.is_some(), "{kind:?}: backed off");
            assert_eq!(book.get(&markets[0]).unwrap().last, None);
        }
    }

    fn thirty_three_mexc_markets(engine: &Mutex<Engine>) -> Vec<InstrumentId> {
        let markets: Vec<InstrumentId> = (0..33)
            .map(|index| id(DataSource::Mexc, &format!("S{index:02}USDT")))
            .collect();
        lock(engine).update(1, markets.clone(), true, T0);
        markets
    }

    #[test]
    fn a_400_to_a_request_for_the_whole_list_is_one_request_and_a_backoff() {
        // MEXC's `/ticker/24hr` (like Gate.io's `/tickers`: see the venues' tests) names no
        // market, so its 400 names none either: halving the rows would ask for the same list
        // over and over. (Gate.io is quoted from its socket first, so it makes no request here.)
        let (engine, book, _) = setup();
        let venue = Venue::failing(FUTURES_LIST, http::Error::Status(400));
        let markets = thirty_three_mexc_markets(&engine);
        venue.round(&engine, T0);
        assert_eq!(venue.0.http.urls().len(), 1, "no halving");
        let failure = ProviderError::new(
            DataSource::Mexc,
            ErrorKind::Transport(http::Error::Status(400)),
        );
        let health = lock(&engine).provider_health();
        let state = health
            .iter()
            .find(|health| health.source == DataSource::Mexc)
            .unwrap();
        assert_eq!(state.last_error, Some(quote_message(&failure)));
        assert!(state.retry_at_ms.is_some(), "backed off");
        assert_eq!(book.get(&markets[0]).unwrap().last, None);
        venue.round(&engine, T0 + 1_000);
        assert_eq!(venue.0.http.urls().len(), 1, "the backoff holds");
    }

    #[test]
    fn an_unknown_symbol_code_in_the_answer_to_the_whole_list_is_one_request_and_a_backoff() {
        // MEXC's whole ticker names no symbol, so "invalid symbol" there is not about any of the
        // rows: the engine must not halve them looking for it.
        let (engine, book, _) = setup();
        let venue = Venue::answering(FUTURES_LIST, r#"{"code":-1121,"msg":"Invalid symbol."}"#);
        let markets = thirty_three_mexc_markets(&engine);
        venue.round(&engine, T0);
        assert_eq!(venue.0.http.urls().len(), 1, "no halving");
        assert!(lock(&engine).provider_health()[0].retry_at_ms.is_some());
        assert_eq!(book.get(&markets[0]).unwrap().last, None);
    }

    #[test]
    fn a_few_bad_symbols_in_a_full_batch_are_found_within_the_budget() {
        let (engine, book, provider) = setup();
        let markets = many_binance(&engine, &provider, 100);
        for bad in [3, 47, 90] {
            provider
                .reject
                .lock()
                .unwrap()
                .insert(markets[bad].symbol.clone());
        }
        round(&engine, &provider, T0);
        assert!(provider.calls().len() <= ISOLATION_BUDGET + 1);
        for (index, market) in markets.iter().enumerate() {
            let quote = book.get(market).unwrap();
            if [3, 47, 90].contains(&index) {
                assert_eq!(quote.freshness, Freshness::Unavailable, "{index}");
            } else {
                assert_eq!(quote.freshness, Freshness::Live, "{index}");
            }
        }
    }

    #[test]
    fn markets_nobody_asks_for_are_forgotten_after_the_grace_period() {
        let (engine, book, provider) = setup();
        let grace = Config::default().idle_grace_ms;
        provider.price("BTCUSDT", 100.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(last(&book, &btc), Some(100.0));

        // Dropped from every sidebar: kept through the grace period, then forgotten.
        lock(&engine).update(1, Vec::new(), true, T0 + 10_000);
        round(&engine, &provider, T0 + 20_000);
        assert_eq!(last(&book, &btc), Some(100.0), "still remembered");
        lock(&engine).expire_leases(T0 + 10_000 + grace + 1);
        assert!(book.get(&btc).is_none());
        assert_eq!(lock(&engine).remembered_markets(), 0);

        // It comes back with no old price to show.
        lock(&engine).update(1, vec![btc.clone()], true, T0 + 2 * grace);
        assert!(book.get(&btc).is_none(), "nothing live until it is fetched");
    }

    #[test]
    fn a_market_asked_for_again_inside_the_grace_period_keeps_its_price() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        lock(&engine).update(1, Vec::new(), true, T0 + 10_000);
        lock(&engine).update(1, vec![btc.clone()], true, T0 + 60_000);
        lock(&engine).update(1, Vec::new(), true, T0 + 70_000);
        // The idle clock restarted at +70 s, so +10 min after the first drop is too soon.
        lock(&engine).expire_leases(T0 + 10_000 + 600_001);
        assert_eq!(last(&book, &btc), Some(100.0));
        lock(&engine).expire_leases(T0 + 70_000 + 600_001);
        assert!(book.get(&btc).is_none());
    }

    #[test]
    fn churning_through_many_markets_keeps_the_engine_bounded() {
        let (engine, book, provider) = setup();
        let grace = Config::default().idle_grace_ms;
        let mut now = T0;
        for batch in 0..20 {
            let markets: Vec<InstrumentId> = (0..50)
                .map(|index| id(DataSource::Binance, &format!("B{batch:02}M{index:02}USDT")))
                .collect();
            for market in &markets {
                provider.price(&market.symbol, 1.0);
            }
            lock(&engine).update(1, markets, true, now);
            round(&engine, &provider, now);
            now += grace / 2;
        }
        // 1,000 markets passed through; only those of the last grace period remain.
        let remembered = lock(&engine).remembered_markets();
        assert!(
            remembered < 4 * 150,
            "{remembered} entries retained for 1,000 markets"
        );
        lock(&engine).update(1, Vec::new(), true, now);
        lock(&engine).expire_leases(now + 2 * grace);
        assert_eq!(lock(&engine).remembered_markets(), 0);
        assert!(
            book.get(&id(DataSource::Binance, "B00M00USDT")).is_none(),
            "the book is pruned too"
        );
    }

    #[test]
    fn a_failing_source_backs_off_alone_keeping_its_last_price_stale() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        provider.price("bitcoin", 7.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        let gecko = id(DataSource::CoinGecko, "bitcoin");
        lock(&engine).update(1, vec![btc.clone(), gecko.clone()], true, T0);
        round(&engine, &provider, T0);

        *provider.failure.lock().unwrap() =
            Some(ProviderError::refused(DataSource::Binance, "boom"));
        round(&engine, &provider, T0 + 5_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, Some(100.0), "last price kept");
        assert_eq!(quote.freshness, Freshness::Stale);
        let health = lock(&engine).provider_health();
        let binance = health
            .iter()
            .find(|health| health.source == DataSource::Binance)
            .unwrap();
        assert_eq!(binance.last_error.as_deref(), Some("Binance error: boom"));
        assert_eq!(binance.last_successful_quote_ms, Some(T0));
        assert!(binance.retry_at_ms.is_some());
        assert!(binance.has_data_gap);
        let before = provider.calls().len();

        // Backoff 5 s: not due at +7 s (5 + 5 = 10), due at +10 s.
        round(&engine, &provider, T0 + 7_000);
        assert_eq!(provider.calls().len(), before);
        round(&engine, &provider, T0 + 10_000);
        assert_eq!(provider.calls().len(), before + 1);
        // The second failure doubles to 10 s.
        round(&engine, &provider, T0 + 15_000);
        assert_eq!(provider.calls().len(), before + 1);
        round(&engine, &provider, T0 + 20_000);
        assert_eq!(provider.calls().len(), before + 2);

        // Recovery resets everything.
        *provider.failure.lock().unwrap() = None;
        round(&engine, &provider, T0 + 40_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.freshness, Freshness::Live);
        assert_eq!(quote.note, None);
        let health = lock(&engine).provider_health();
        let binance = health
            .iter()
            .find(|health| health.source == DataSource::Binance)
            .unwrap();
        assert_eq!(binance.last_error, None);
        assert_eq!(binance.last_successful_quote_ms, Some(T0 + 40_000));
    }

    #[test]
    fn a_failure_with_no_history_says_why_instead_of_a_bare_dash() {
        let (engine, book, provider) = setup();
        *provider.failure.lock().unwrap() = Some(ProviderError::new(
            DataSource::Binance,
            ErrorKind::RateLimited,
        ));
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, None);
        assert_eq!(quote.freshness, Freshness::Unavailable);
        assert_eq!(quote.note.as_deref(), Some("Rate limited by the provider"));
    }

    #[test]
    fn a_rate_limit_backs_off_further_than_a_plain_failure() {
        let (engine, _book, provider) = setup();
        *provider.failure.lock().unwrap() = Some(ProviderError::new(
            DataSource::Binance,
            ErrorKind::RateLimited,
        ));
        lock(&engine).update(1, vec![id(DataSource::Binance, "BTCUSDT")], true, T0);
        round(&engine, &provider, T0);
        round(&engine, &provider, T0 + 14_000);
        assert_eq!(provider.calls().len(), 1, "15 s minimum");
        round(&engine, &provider, T0 + 15_000);
        assert_eq!(provider.calls().len(), 2);
    }

    #[test]
    fn a_bad_symbol_is_found_by_halving_and_left_out_for_ten_minutes() {
        let (engine, book, provider) = setup();
        for symbol in ["AAAUSDT", "BBBUSDT", "CCCUSDT", "DDDUSDT"] {
            provider.price(symbol, 10.0);
        }
        provider.reject.lock().unwrap().insert("CCCUSDT".to_owned());
        let instruments: Vec<InstrumentId> = ["AAAUSDT", "BBBUSDT", "CCCUSDT", "DDDUSDT"]
            .iter()
            .map(|s| id(DataSource::Binance, s))
            .collect();
        lock(&engine).update(1, instruments.clone(), true, T0);
        round(&engine, &provider, T0);

        assert_eq!(last(&book, &instruments[0]), Some(10.0));
        assert_eq!(last(&book, &instruments[1]), Some(10.0));
        assert_eq!(last(&book, &instruments[3]), Some(10.0));
        let bad = book.get(&instruments[2]).unwrap();
        assert_eq!(bad.last, None);
        assert_eq!(
            bad.note.as_deref(),
            Some("The provider doesn't know this market")
        );

        // The next rounds skip the bad one: every call after the first omits it.
        let first_round_calls = provider.calls().len();
        round(&engine, &provider, T0 + 5_000);
        for (_, symbols) in &provider.calls()[first_round_calls..] {
            assert!(!symbols.contains(&"CCCUSDT".to_owned()), "{symbols:?}");
        }
        // After ten minutes it is tried again.
        let before = provider.calls().len();
        round(&engine, &provider, T0 + 601_000);
        assert!(
            provider.calls()[before..]
                .iter()
                .any(|(_, symbols)| symbols.contains(&"CCCUSDT".to_owned()))
        );
    }

    #[test]
    fn if_every_symbol_is_rejected_the_source_is_treated_as_down_not_the_symbols() {
        let (engine, book, provider) = setup();
        provider.reject.lock().unwrap().insert("AAAUSDT".to_owned());
        let only = id(DataSource::Binance, "AAAUSDT");
        lock(&engine).update(1, vec![only.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(
            book.get(&only).unwrap().note.as_deref(),
            Some("The provider returned no quote"),
            "no neighbour answered, so the symbol is not blamed"
        );
        round(&engine, &provider, T0 + 5_000);
        assert_eq!(
            provider.calls().len(),
            2,
            "and it is retried at the normal pace"
        );
    }

    #[test]
    fn missing_credentials_mark_stocks_unsupported_and_retry_after_a_minute() {
        let (engine, book, provider) = setup();
        *provider.failure.lock().unwrap() = Some(ProviderError::new(
            DataSource::Alpaca,
            ErrorKind::MissingKey,
        ));
        let aapl = id(DataSource::Alpaca, "AAPL");
        lock(&engine).update(1, vec![aapl.clone()], true, T0);
        round(&engine, &provider, T0);
        let quote = book.get(&aapl).unwrap();
        assert_eq!(quote.freshness, Freshness::Unsupported);
        assert_eq!(
            quote.note.as_deref(),
            Some("Connect Alpaca in Settings to see stock quotes"),
            "a row says what the key is for, not what a chart needs"
        );
        assert_eq!(
            lock(&engine).provider_health()[0].last_error.as_deref(),
            Some("Connect Alpaca in Settings to see stock quotes")
        );
        round(&engine, &provider, T0 + 30_000);
        assert_eq!(provider.calls().len(), 1);
        round(&engine, &provider, T0 + 61_000);
        assert_eq!(provider.calls().len(), 2);
    }

    #[test]
    fn a_cap_the_venue_answers_from_a_kept_reading_goes_stale_as_the_reading_ages() {
        // Offline, a cap venue answers every round with the reading it kept: the round succeeds,
        // and the price is as old as the reading, not as new as the round.
        let (engine, book, provider) = setup();
        let total = id(DataSource::CryptoCap, "TOTAL");
        provider.price("TOTAL", 1.68e12);
        provider.stamp("TOTAL", T0 - 3 * 60_000);
        lock(&engine).update(1, vec![total.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(book.get(&total).unwrap().freshness, Freshness::Live);
        // Ten minutes after the reading it is stale, though a round has just succeeded with it.
        round(&engine, &provider, T0 + 7 * 60_000 + 1_000);
        let quote = book.get(&total).unwrap();
        assert_eq!(quote.freshness, Freshness::Stale);
        assert_eq!(quote.last, Some(1.68e12), "dimmed, not dropped");
        // A binance price stamped as long ago is current: it is as old as the round that read it.
        let btc = id(DataSource::Binance, "BTCUSDT");
        provider.price("BTCUSDT", 100.0);
        provider.stamp("BTCUSDT", T0 - 3 * 60_000);
        lock(&engine).update(1, vec![total, btc.clone()], true, T0 + 8 * 60_000);
        round(&engine, &provider, T0 + 8 * 60_000);
        assert_eq!(book.get(&btc).unwrap().freshness, Freshness::Live);
    }

    #[test]
    fn prices_age_into_stale_when_nothing_refreshes_them() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        round(&engine, &provider, T0);
        assert_eq!(book.get(&btc).unwrap().freshness, Freshness::Live);
        lock(&engine).age_quotes(T0 + 44_000);
        assert_eq!(book.get(&btc).unwrap().freshness, Freshness::Live);
        lock(&engine).age_quotes(T0 + 46_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.freshness, Freshness::Stale);
        assert_eq!(quote.last, Some(100.0), "dimmed, not dropped");
        // Becoming visible again ages quotes that went unpolled meanwhile.
        lock(&engine).update(1, vec![btc.clone()], true, T0 + 100_000);
        assert_eq!(book.get(&btc).unwrap().freshness, Freshness::Stale);
    }

    #[test]
    fn coinbase_is_fed_by_the_socket_with_rest_as_a_fallback() {
        let (engine, book, provider) = setup();
        provider.price("BTC-USD", 100.0);
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Coinbase),
            vec![VenueSymbol::new(DataSource::Coinbase, "BTC-USD")]
        );

        // The socket has not answered yet: REST waits out the fallback delay.
        round(&engine, &provider, T0 + 1_000);
        assert!(provider.calls().is_empty());
        round(&engine, &provider, T0 + 6_000);
        assert_eq!(
            provider.calls().len(),
            1,
            "REST fills a product the socket has not answered"
        );

        // A tick lands: the socket now owns the price and REST stays quiet...
        lock(&engine).receive_ticks(vec![tick("btc-usd", 105.0, Some(100.0))], T0 + 7_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, Some(105.0));
        assert!((quote.change_percent.unwrap() - 5.0).abs() < 1e-9);
        round(&engine, &provider, T0 + 20_000);
        assert_eq!(provider.calls().len(), 1);
        // ...until it has been quiet for 30 s, when REST refreshes it.
        round(&engine, &provider, T0 + 37_000);
        assert_eq!(provider.calls().len(), 2);
    }

    #[test]
    fn a_source_that_answers_from_kept_prices_is_asked_however_often_its_socket_ticks() {
        let (engine, _book, _provider) = setup();
        let eurusd = id(DataSource::Tiingo, "eurusd");
        lock(&engine).update(1, vec![eurusd], true, T0);
        for second in [5, 10, 15] {
            let now = T0 + second * 1_000;
            let mut ticked = tick("eurusd", 1.1, None);
            ticked.source = DataSource::Tiingo;
            lock(&engine).receive_ticks(vec![ticked], now);
            let plan = lock(&engine).plan(now);
            assert_eq!(plan.len(), 1, "at {second} s");
        }
    }

    #[test]
    fn a_source_polled_beside_its_socket_keeps_its_backoff_when_a_tick_arrives() {
        let (engine, _book, _provider) = setup();
        let eurusd = id(DataSource::Biquote, "EURUSD");
        lock(&engine).update(1, vec![eurusd], true, T0);
        let mut planned = lock(&engine).plan(T0);
        let refused = ProviderError::new(DataSource::Biquote, ErrorKind::RateLimited);
        let outcome = Outcome::failing(vec!["EURUSD".to_owned()], refused);
        lock(&engine).apply(&planned.remove(0), &outcome, T0, T0);

        let mut ticked = tick("EURUSD", 1.1, None);
        ticked.source = DataSource::Biquote;
        lock(&engine).receive_ticks(vec![ticked], T0 + 5_000);

        assert!(lock(&engine).plan(T0 + 5_000).is_empty());
        let health = lock(&engine).provider_health();
        assert!(
            health.iter().all(|health| health.last_error.is_some()),
            "{health:?}"
        );
    }

    #[test]
    fn a_poll_that_says_nothing_of_a_market_takes_its_state_from_the_ticks() {
        let refused = ProviderError::new(DataSource::Biquote, ErrorKind::RateLimited);
        let unanswered = Outcome {
            complete: true,
            ..Outcome::default()
        };
        let rejected = Outcome {
            complete: true,
            rejected: ["EURUSD".to_owned()].into(),
            ..Outcome::default()
        };
        let failed = Outcome::failing(vec!["EURUSD".to_owned()], refused);
        for silent in [failed, unanswered, rejected] {
            let (engine, book, _provider) = setup();
            let eurusd = id(DataSource::Biquote, "EURUSD");
            lock(&engine).update(1, vec![eurusd.clone()], true, T0);
            let planned = lock(&engine).plan(T0).remove(0);
            let quote = SourceQuote {
                price: 1.2,
                ..SourceQuote::default()
            };
            let open = Outcome::from_quotes([("EURUSD".to_owned(), quote)].into());
            lock(&engine).apply(&planned, &open, T0, T0);
            lock(&engine).apply(&planned, &silent, T0 + 5_000, T0 + 5_000);

            let before = book.get(&eurusd);
            let mut ticked = tick("EURUSD", 1.3, None);
            ticked.source = DataSource::Biquote;
            lock(&engine).receive_ticks(vec![ticked], T0 + 6_000);
            assert_eq!(book.get(&eurusd), before, "{silent:?}");
        }
    }

    #[test]
    fn a_tick_without_market_state_waits_for_a_poll_and_takes_what_it_said() {
        let (engine, book, _provider) = setup();
        let eurusd = id(DataSource::Biquote, "EURUSD");
        lock(&engine).update(1, vec![eurusd.clone()], true, T0);
        let ticked = |price, at| {
            let mut ticked = tick("EURUSD", price, None);
            ticked.source = DataSource::Biquote;
            lock(&engine).receive_ticks(vec![ticked], at);
            book.get(&eurusd).map(|quote| (quote.last, quote.freshness))
        };
        // The hub sends a shut market's last quote on subscribing, maybe before any poll.
        assert_eq!(ticked(1.1, T0), None);

        let poll = |shut, at| {
            let planned = lock(&engine).plan(at).remove(0);
            let quote = SourceQuote {
                price: 1.2,
                market_closed: shut,
                ..SourceQuote::default()
            };
            let outcome = Outcome::from_quotes([("EURUSD".to_owned(), quote)].into());
            lock(&engine).apply(&planned, &outcome, at, at);
        };
        poll(true, T0 + 5_000);
        assert_eq!(
            ticked(1.1, T0 + 5_100),
            Some((Some(1.1), Freshness::MarketClosed)),
            "a tick queued before the poll does not reopen the market"
        );
        poll(false, T0 + 10_000);
        assert_eq!(ticked(1.3, T0 + 10_100), Some((Some(1.3), Freshness::Live)));
        // A poll too long ago says nothing of now.
        assert_eq!(
            ticked(1.4, T0 + 60_000).and_then(|(last, _)| last),
            Some(1.3)
        );
    }

    /// Polls `engine`'s one Bitstamp market as its ticker answers: at `at`, with no trade's time.
    fn bitstamp_poll(engine: &Mutex<Engine>, price: f64, at: i64) {
        bitstamp_poll_holding(engine, price, at, None);
    }

    /// A round that also holds an extended-hours price beside the market's own, as a stock's poll
    /// does outside its regular session.
    fn bitstamp_poll_holding(
        engine: &Mutex<Engine>,
        price: f64,
        at: i64,
        extended: Option<ExtendedQuote>,
    ) {
        let planned = lock(engine).plan(at).remove(0);
        let quote = SourceQuote {
            price,
            previous_day_price: Some(100.0),
            volume_24h: Some(7.0),
            timestamp_ms: Some(at),
            trade_time_unknown: true,
            extended,
            ..SourceQuote::default()
        };
        let outcome = Outcome::from_quotes([("BTCUSD".to_owned(), quote)].into());
        lock(engine).apply(&planned, &outcome, at, at);
    }

    fn bitstamp_trade(engine: &Mutex<Engine>, price: f64, traded: i64, now: i64) {
        let mut ticked = tick("BTCUSD", price, None);
        ticked.source = DataSource::Bitstamp;
        ticked.quote.timestamp_ms = Some(traded);
        lock(engine).receive_ticks(vec![ticked], now);
    }

    #[test]
    fn a_price_is_dated_only_by_what_shows_when_it_traded() {
        let (engine, book, _provider) = setup();
        let btc = id(DataSource::Bitstamp, "BTCUSD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        let row = || {
            let row = book.get(&btc).expect("a row");
            (row.last, row.timestamp_ms, row.freshness)
        };
        // A last price that may be days old is shown, and has no time a price alert could take.
        bitstamp_poll(&engine, 110.0, T0);
        assert_eq!(row(), (Some(110.0), None, Freshness::Live));
        bitstamp_poll(&engine, 110.0, T0 + 10_000);
        assert_eq!(row(), (Some(110.0), None, Freshness::Live));
        // It moved, so it traded after the answer that had the old price.
        bitstamp_poll(&engine, 111.0, T0 + 20_000);
        assert_eq!(row().1, Some(T0 + 10_000));
        // A trade gives its own time, which an answer repeating its price keeps.
        bitstamp_trade(&engine, 112.0, T0 + 24_000, T0 + 24_100);
        assert_eq!(row().1, Some(T0 + 24_000));
        bitstamp_poll(&engine, 112.0, T0 + 30_000);
        assert_eq!(row().1, Some(T0 + 24_000));
    }

    #[test]
    fn a_trade_queued_while_a_poll_ran_does_not_roll_the_row_back() {
        let (engine, book, _provider) = setup();
        let btc = id(DataSource::Bitstamp, "BTCUSD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        bitstamp_poll(&engine, 110.0, T0 + 10_000);
        let polled = book.get(&btc);
        bitstamp_trade(&engine, 90.0, T0 + 9_900, T0 + 10_100);
        assert_eq!(book.get(&btc), polled, "the answer already saw that trade");

        bitstamp_trade(&engine, 120.0, T0 + 10_200, T0 + 10_300);
        let row = book.get(&btc).expect("a row");
        assert_eq!(
            (row.last, row.change, row.volume),
            (Some(120.0), Some(20.0), Some(7.0))
        );

        let long_after = T0 + 10_000 + Config::default().stream_reference_ms + 1;
        bitstamp_trade(&engine, 130.0, long_after, long_after);
        let row = book.get(&btc).expect("a row");
        assert_eq!(
            (row.last, row.change, row.volume),
            (Some(130.0), None, None)
        );
    }

    /// The extended price beside a row belongs to the session it was quoted in: a trade of the
    /// next session must drop it, or the row would keep showing yesterday's close as its own
    /// after the open.
    #[test]
    fn a_tick_keeps_the_extended_price_only_while_it_still_holds() {
        let (engine, book, _provider) = setup();
        let btc = id(DataSource::Bitstamp, "BTCUSD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);

        // Tuesday 14 November 2023's close in New York, the Wednesday's open, and its close.
        let yesterday_close = parse_iso8601("2023-11-14T21:00:00Z").unwrap();
        let open = parse_iso8601("2023-11-15T14:30:00Z").unwrap();
        let today_close = parse_iso8601("2023-11-15T21:00:00Z").unwrap();
        let pre = ExtendedQuote {
            session: ExtendedSession::Pre,
            price: 352.455,
            timestamp_ms: open - 30 * 60_000,
            regular_close: 354.0,
            previous_close: Some(358.54),
            regular_close_ms: yesterday_close,
        };
        let post = ExtendedQuote {
            session: ExtendedSession::Post,
            price: 352.9,
            timestamp_ms: today_close + 5 * 60_000,
            regular_close: 354.0,
            previous_close: Some(358.54),
            regular_close_ms: today_close,
        };

        // Before the open the pre-market price is still the session's own.
        bitstamp_poll_holding(&engine, 354.0, open - 60_000, Some(pre));
        bitstamp_trade(&engine, 354.5, open - 59_000, open - 58_000);
        assert_eq!(book.get(&btc).and_then(|row| row.extended), Some(pre));

        // At the open it no longer holds: the first regular trade of the day drops it, so the row
        // shows its own price instead of yesterday's close beside a price it has moved past.
        bitstamp_poll_holding(&engine, 354.0, open - 5_000, Some(pre));
        bitstamp_trade(&engine, 355.0, open + 100, open + 50);
        let row = book.get(&btc).expect("a row");
        assert_eq!(row.last, Some(355.0));
        assert_eq!(row.extended, None, "the session has opened");

        // After the close a late regular trade keeps the post price the poll held: it still holds
        // until the next open.
        let poll_at = today_close + 5 * 60_000;
        bitstamp_poll_holding(&engine, 354.0, poll_at, Some(post));
        bitstamp_trade(&engine, 353.5, poll_at + 1_000, poll_at + 2_000);
        assert_eq!(book.get(&btc).and_then(|row| row.extended), Some(post));
    }

    #[test]
    fn ticks_for_unwatched_products_are_ignored_and_hiding_closes_the_socket_set() {
        let (engine, book, _provider) = setup();
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        lock(&engine).receive_ticks(vec![tick("DOGE-USD", 1.0, None)], T0);
        assert!(
            book.get(&InstrumentId::new(DataSource::Coinbase, "DOGE-USD"))
                .is_none()
        );
        lock(&engine).update(1, vec![btc], false, T0 + 1);
        assert!(
            lock(&engine)
                .stream_products(DataSource::Coinbase)
                .is_empty()
        );
    }

    #[test]
    fn a_tick_is_matched_to_its_market_through_the_venues_grammar() {
        let (engine, book, _provider) = setup();
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        lock(&engine).receive_ticks(vec![tick("btc-usd", 42.0, None)], T0);
        assert_eq!(last(&book, &btc), Some(42.0));
    }

    const DAY: i64 = 86_400_000;
    /// 2023-11-14 22:13 UTC; `T0`'s day turns 1 h 47 min later.
    const MIDNIGHT: i64 = (T0 / DAY + 1) * DAY;

    /// A round of prices, then the look-ups of the previous closes it left to the background, run
    /// here one after the other as the lanes would.
    fn refresh(engine: &Arc<Mutex<Engine>>, provider: &FakeProvider, now: i64) {
        round(engine, provider, now);
        let due = lock(engine).claim_references(now);
        for instrument in &due {
            look_up_reference(engine, provider, instrument, now);
        }
    }

    #[test]
    fn a_round_of_prices_asks_for_no_candles() {
        let (engine, _book, provider) = previous_close();
        many_binance(&engine, &provider, 3);
        round(&engine, &provider, T0);
        assert!(provider.reference_calls.lock().unwrap().is_empty());
        assert_eq!(lock(&engine).claim_references(T0).len(), 3);
    }

    #[test]
    fn a_look_up_in_flight_is_not_handed_out_twice_and_a_lost_one_is_asked_again() {
        let (engine, _book, provider) = previous_close();
        many_binance(&engine, &provider, 2);
        assert_eq!(lock(&engine).claim_references(T0).len(), 2);
        assert!(lock(&engine).claim_references(T0 + 1_000).is_empty());
        // Neither came back: after the claim has run out they are asked for again.
        assert_eq!(
            lock(&engine)
                .claim_references(T0 + REFERENCE_CLAIM_MS)
                .len(),
            2
        );
    }

    #[test]
    fn a_quiet_market_is_shown_again_when_its_day_turns() {
        let (engine, book, provider) = previous_close();
        provider.price("BTCUSDT", 100.0);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTCUSDT".into(), 80.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        refresh(&engine, &provider, T0);
        assert_eq!(
            book.get(&btc).unwrap().change_basis,
            Some(ChangeBasis::PreviousClose)
        );

        // No price arrives and no look-up has run, yet yesterday's measure is not left standing.
        lock(&engine).plan(MIDNIGHT + 1_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::Rolling24h));
        assert!((quote.change_percent.unwrap() - 100.0).abs() < 1e-9);
    }

    fn previous_close() -> (Arc<Mutex<Engine>>, WatchlistQuoteBook, Arc<FakeProvider>) {
        let (engine, book, provider) = setup();
        lock(&engine).set_daily_change(DailyChange::PreviousClose, T0);
        (engine, book, provider)
    }

    #[test]
    fn the_rolling_24_hours_look_nothing_up() {
        let (engine, book, provider) = setup();
        provider.price("BTCUSDT", 100.0);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTCUSDT".into(), 80.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        refresh(&engine, &provider, T0);
        assert!(provider.reference_calls.lock().unwrap().is_empty());
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::Rolling24h));
        assert!((quote.change_percent.unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn since_the_previous_close_a_crypto_market_is_measured_from_it() {
        let (engine, book, provider) = previous_close();
        provider.price("BTCUSDT", 100.0);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTCUSDT".into(), 80.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);

        // The first round shows the exchange's figure and looks the reference up behind it.
        refresh(&engine, &provider, T0);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::PreviousClose));
        assert_eq!(quote.change, Some(20.0));
        assert!((quote.change_percent.unwrap() - 25.0).abs() < 1e-9);

        // Later prices keep the reference; it is asked for once.
        provider.price("BTCUSDT", 88.0);
        refresh(&engine, &provider, T0 + 10_000);
        let quote = book.get(&btc).unwrap();
        assert!((quote.change_percent.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(provider.reference_calls.lock().unwrap().len(), 1);

        // Back to the rolling 24 hours: the exchange's own figure again, without a new request.
        lock(&engine).set_daily_change(DailyChange::Rolling24h, T0 + 11_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::Rolling24h));
        assert!((quote.change_percent.unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn a_tick_is_measured_from_the_reference_too() {
        let (engine, book, provider) = previous_close();
        provider.price("BTC-USD", 110.0);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTC-USD".into(), 100.0);
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        refresh(&engine, &provider, T0);
        lock(&engine).receive_ticks(vec![tick("BTC-USD", 120.0, Some(60.0))], T0 + 7_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, Some(120.0));
        assert!((quote.change_percent.unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn markets_with_no_tradingview_day_are_left_alone() {
        let (engine, book, provider) = previous_close();
        provider.price("AAPL", 1.0);
        provider.price("bitcoin", 7.0);
        let wanted = vec![
            id(DataSource::Alpaca, "AAPL"),
            id(DataSource::CoinGecko, "bitcoin"),
        ];
        lock(&engine).update(1, wanted.clone(), true, T0);
        refresh(&engine, &provider, T0);
        assert!(provider.reference_calls.lock().unwrap().is_empty());
        for instrument in &wanted {
            assert_eq!(
                book.get(instrument).unwrap().change_basis,
                Some(ChangeBasis::for_source(instrument.source)),
                "{instrument:?}"
            );
        }
    }

    #[test]
    fn a_currency_pair_is_measured_from_the_close_of_its_trading_day() {
        let (engine, book, provider) = previous_close();
        provider.price("EUR_USD", 1.1);
        provider
            .references
            .lock()
            .unwrap()
            .insert("EUR_USD".into(), 1.0);
        let pair = id(DataSource::Oanda, "EUR_USD");
        lock(&engine).update(1, vec![pair.clone()], true, T0);
        refresh(&engine, &provider, T0);
        let quote = book.get(&pair).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::PreviousClose));
        assert!((quote.change_percent.unwrap() - 10.0).abs() < 1e-9);

        // 17:00 New York on the next day (22:00 UTC in November) turns a pair's day, not 00:00 UTC;
        // `T0` is 22:13 UTC, already past the day's own turn.
        let rollover = (T0 / DAY + 1) * DAY + 22 * 3_600_000;
        provider.references.lock().unwrap().clear();
        refresh(&engine, &provider, rollover - 10_000);
        assert_eq!(provider.reference_calls.lock().unwrap().len(), 1);
        refresh(&engine, &provider, rollover + 10_000);
        assert_eq!(provider.reference_calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_new_utc_day_drops_yesterdays_reference_until_todays_is_found() {
        let (engine, book, provider) = previous_close();
        provider.price("BTCUSDT", 100.0);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTCUSDT".into(), 80.0);
        let btc = id(DataSource::Binance, "BTCUSDT");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        refresh(&engine, &provider, T0);

        // Past midnight, before the new reference arrives, yesterday's must not be used.
        provider.references.lock().unwrap().clear();
        refresh(&engine, &provider, MIDNIGHT + 10_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::Rolling24h));
        assert_eq!(provider.reference_calls.lock().unwrap().len(), 2);

        // A market that gave none is asked again only after the retry pause.
        refresh(&engine, &provider, MIDNIGHT + 20_000);
        assert_eq!(provider.reference_calls.lock().unwrap().len(), 2);
        provider
            .references
            .lock()
            .unwrap()
            .insert("BTCUSDT".into(), 90.0);
        let retry = Config::default().reference_retry_ms;
        refresh(&engine, &provider, MIDNIGHT + 10_000 + retry);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.change_basis, Some(ChangeBasis::PreviousClose));
        assert!((quote.change_percent.unwrap() - (100.0 / 90.0 - 1.0) * 100.0).abs() < 1e-9);
    }

    #[test]
    fn only_a_few_references_are_looked_up_a_round() {
        let (engine, _book, provider) = previous_close();
        many_binance(&engine, &provider, 12);
        refresh(&engine, &provider, T0);
        assert_eq!(
            provider.reference_calls.lock().unwrap().len(),
            Config::default().reference_lookups_per_round
        );
        refresh(&engine, &provider, T0 + 5_000);
        assert_eq!(
            provider.reference_calls.lock().unwrap().len(),
            2 * Config::default().reference_lookups_per_round
        );
    }

    #[test]
    fn a_rest_refresh_of_a_streamed_market_keeps_the_sockets_reference_for_a_while() {
        let (engine, book, provider) = setup();
        *provider.without_reference.lock().unwrap() = true;
        provider.price("BTC-USD", 110.0);
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc.clone()], true, T0);
        lock(&engine).receive_ticks(vec![tick("BTC-USD", 105.0, Some(100.0))], T0 + 7_000);

        // The socket goes quiet; REST brings a new price and no price a day ago: the change is
        // still measured against the reference the socket gave.
        round(&engine, &provider, T0 + 37_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, Some(110.0));
        assert!((quote.change_percent.unwrap() - 10.0).abs() < 1e-9);

        // Ten minutes on with no tick, the reference is too old to say what a day ago was.
        lock(&engine).update(1, vec![btc.clone()], true, T0 + 700_000);
        round(&engine, &provider, T0 + 700_000);
        let quote = book.get(&btc).unwrap();
        assert_eq!(quote.last, Some(110.0));
        assert_eq!(quote.change_percent, None);
    }

    #[test]
    fn a_streamed_market_the_socket_never_answered_has_no_change_from_rest() {
        let (engine, book, provider) = setup();
        *provider.without_reference.lock().unwrap() = true;
        provider.price("ETH-USD", 50.0);
        let eth = id(DataSource::Coinbase, "ETH-USD");
        lock(&engine).update(1, vec![eth.clone()], true, T0);
        round(&engine, &provider, T0 + 6_000);
        let quote = book.get(&eth).unwrap();
        assert_eq!(quote.last, Some(50.0));
        assert_eq!(quote.change, None);
    }

    #[test]
    fn a_reference_is_forgotten_with_its_market() {
        let (engine, _book, _provider) = setup();
        let btc = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![btc], true, T0);
        lock(&engine).receive_ticks(vec![tick("BTC-USD", 105.0, Some(100.0))], T0 + 1_000);
        assert!(lock(&engine).remembered_markets() > 0);

        // Nobody asks for it any more: marked idle, then forgotten once the grace has passed.
        let grace = Config::default().idle_grace_ms;
        lock(&engine).update(1, Vec::new(), true, T0 + 10_000);
        lock(&engine).expire_leases(T0 + 10_000 + grace + 1);
        assert_eq!(lock(&engine).remembered_markets(), 0);
    }

    #[test]
    fn each_streamed_source_has_its_own_products_and_takes_only_its_own_ticks() {
        let (engine, book, provider) = setup();
        provider.price("BTC-USDT", 100.0);
        let okx = id(DataSource::Okx, "btc-usdt");
        let coinbase = id(DataSource::Coinbase, "BTC-USD");
        lock(&engine).update(1, vec![okx.clone(), coinbase.clone()], true, T0);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Okx),
            vec![VenueSymbol::new(DataSource::Okx, "BTC-USDT")]
        );
        assert_eq!(
            lock(&engine).stream_products(DataSource::Coinbase),
            vec![VenueSymbol::new(DataSource::Coinbase, "BTC-USD")]
        );

        // A Coinbase tick under an OKX product's name does not reach the OKX market.
        let mut stray = tick("BTC-USDT", 1.0, None);
        stray.source = DataSource::Coinbase;
        let mut own = tick("BTC-USDT", 105.0, Some(100.0));
        own.source = DataSource::Okx;
        lock(&engine).receive_ticks(vec![stray], T0 + 1_000);
        assert!(book.get(&okx).is_none());
        lock(&engine).receive_ticks(vec![own], T0 + 2_000);
        assert_eq!(book.get(&okx).unwrap().last, Some(105.0));
        assert!(book.get(&coinbase).is_none());

        // The socket owns the OKX price: REST waits, and refreshes it after 30 quiet seconds.
        round(&engine, &provider, T0 + 20_000);
        assert!(
            provider
                .calls()
                .iter()
                .all(|call| call.0 != DataSource::Okx)
        );
        round(&engine, &provider, T0 + 33_000);
        assert!(
            provider
                .calls()
                .iter()
                .any(|call| call.0 == DataSource::Okx)
        );
    }

    #[test]
    fn bare_coinbase_symbols_subscribe_under_their_product_id() {
        let (engine, _book, _provider) = setup();
        lock(&engine).update(1, vec![id(DataSource::Coinbase, "eth")], true, T0);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Coinbase),
            vec![VenueSymbol::new(DataSource::Coinbase, "ETH-USD")]
        );
    }

    #[test]
    fn a_socket_that_follows_the_focused_row_streams_that_one_market_and_nothing_without_it() {
        let (engine, _book, provider) = keyed_setup();
        let aapl = id(DataSource::Alpaca, "AAPL");
        let msft = id(DataSource::Alpaca, "MSFT");
        lock(&engine).update(1, vec![aapl.clone(), msft.clone()], true, T0);
        assert!(
            lock(&engine).stream_products(DataSource::Alpaca).is_empty(),
            "no row is selected, so no connection carries anything"
        );

        lock(&engine).set_focus(1, Some(aapl.clone()), T0 + 1);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Alpaca),
            vec![VenueSymbol::new(DataSource::Alpaca, "AAPL")],
            "the selected row alone, not the visible one beside it"
        );
        lock(&engine).set_focus(1, Some(msft.clone()), T0 + 2);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Alpaca),
            vec![VenueSymbol::new(DataSource::Alpaca, "MSFT")],
            "a new selection moves the one subscription"
        );
        lock(&engine).set_focus(1, None, T0 + 3);
        assert!(
            lock(&engine).stream_products(DataSource::Alpaca).is_empty(),
            "deselecting closes the socket's set"
        );

        // The 5s round still asks for every visible row of the source, as for every source polled
        // beside its socket: only the socket is focused.
        lock(&engine).set_focus(1, Some(aapl), T0 + 4);
        round(&engine, &provider, T0 + 4);
        assert!(
            provider
                .calls()
                .iter()
                .any(|(source, symbols)| *source == DataSource::Alpaca
                    && symbols.iter().any(|symbol| symbol == "AAPL")),
            "a tick is no previous close, volume or extended price: {:?}",
            provider.calls()
        );
    }

    #[test]
    fn a_focus_survives_a_republish_and_is_dropped_with_the_row_it_names() {
        let (engine, _book, _provider) = keyed_setup();
        let aapl = id(DataSource::Alpaca, "AAPL");
        let msft = id(DataSource::Alpaca, "MSFT");
        let tsla = id(DataSource::Alpaca, "TSLA");
        lock(&engine).update(1, vec![aapl.clone(), msft.clone()], true, T0);
        lock(&engine).set_focus(1, Some(aapl.clone()), T0 + 1);
        // A new row joins: the sidebar publishes its list again, and AAPL keeps the socket.
        lock(&engine).update(1, vec![aapl.clone(), msft.clone(), tsla], true, T0 + 2);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Alpaca),
            vec![VenueSymbol::new(DataSource::Alpaca, "AAPL")]
        );
        // A filter hides the selected row: it is no focus of a list that does not show it.
        lock(&engine).update(1, vec![msft], true, T0 + 3);
        assert!(lock(&engine).stream_products(DataSource::Alpaca).is_empty());
    }

    #[test]
    fn an_option_contract_is_never_subscribed_to_the_stock_socket() {
        let (engine, _book, _provider) = keyed_setup();
        let contract = id(DataSource::Alpaca, "AAPL261218C00200000");
        lock(&engine).update(1, vec![contract.clone()], true, T0);
        lock(&engine).set_focus(1, Some(contract), T0 + 1);
        assert!(
            lock(&engine).stream_products(DataSource::Alpaca).is_empty(),
            "options are their own stream, which no stock socket carries"
        );
    }

    #[test]
    fn saving_the_alpaca_keys_starts_the_socket_without_a_restart() {
        let rig = Rig::new();
        let provider = FakeProvider::over(&rig);
        let engine = Mutex::new(Engine::new(
            WatchlistQuoteBook::default(),
            Config::default(),
            &provider,
        ));
        let aapl = id(DataSource::Alpaca, "AAPL");
        lock(&engine).update(1, vec![aapl.clone()], true, T0);
        lock(&engine).set_focus(1, Some(aapl), T0 + 1);
        assert!(
            lock(&engine).stream_products(DataSource::Alpaca).is_empty(),
            "no keys, no socket: the row is polled"
        );

        // The keys arrive while the app runs: the next look at the supplies opens the socket.
        rig.credentials.save_alpaca("key-id", "secret");
        lock(&engine).refresh_supplies(&provider, T0 + 2);
        assert_eq!(
            lock(&engine).stream_products(DataSource::Alpaca),
            vec![VenueSymbol::new(DataSource::Alpaca, "AAPL")]
        );
    }

    #[test]
    fn a_market_is_asked_for_by_its_id_whatever_it_was_typed_as() {
        let (engine, _book, provider) = setup();
        for (source, typed, named) in [
            (DataSource::Alpaca, "aapl", "AAPL"),
            (DataSource::Oanda, "eur_usd", "EUR_USD"),
            (DataSource::CoinGecko, "Bitcoin", "bitcoin"),
            (DataSource::Binance, "btc/usdt", "BTCUSDT"),
        ] {
            lock(&engine).update(1, vec![id(source, typed)], true, T0);
            round(&engine, &provider, T0);
            let asked: Vec<_> = provider
                .calls()
                .into_iter()
                .filter(|(asked, _)| *asked == source)
                .flat_map(|(_, symbols)| symbols)
                .collect();
            assert_eq!(asked, [named.to_owned()], "{source:?} {typed}");
        }
    }

    #[test]
    fn dex_pairs_wait_for_their_network_then_batch_by_it() {
        let (engine, book, provider) = setup();
        provider.price("0xabc", 3.0);
        provider
            .chains
            .lock()
            .unwrap()
            .insert("0xabc".to_owned(), "base".to_owned());
        let pair = id(DataSource::DexScreener, "0xabc");
        let lost = id(DataSource::DexScreener, "0xlost");
        lock(&engine).update(1, vec![pair.clone(), lost.clone()], true, T0);

        round(&engine, &provider, T0);
        assert_eq!(
            last(&book, &pair),
            Some(3.0),
            "chain resolved, then priced in the same round"
        );
        let calls = provider.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, vec!["0xabc".to_owned()]);
        let lost_quote = book.get(&lost).unwrap();
        assert_eq!(
            lost_quote.note.as_deref(),
            Some("Couldn't find this pair's network")
        );
        // Not asked again this session.
        assert!(lock(&engine).missing_chains().is_empty());
    }

    #[test]
    fn index_charts_are_unsupported_not_polled() {
        let (engine, book, provider) = setup();
        let cmc = id(DataSource::CoinMarketCap, "fear-greed");
        lock(&engine).update(1, vec![cmc.clone()], true, T0);
        round(&engine, &provider, T0);
        assert!(provider.calls().is_empty());
        assert_eq!(book.get(&cmc).unwrap().freshness, Freshness::Unsupported);
    }

    #[test]
    fn large_batches_are_split_to_the_providers_limit() {
        let (engine, _book, provider) = setup();
        let instruments: Vec<InstrumentId> = (0..45)
            .map(|index| id(DataSource::Coinbase, &format!("A{index}-USD")))
            .collect();
        for instrument in &instruments {
            provider.price(&instrument.canonical_symbol(), 1.0);
        }
        lock(&engine).update(1, instruments, true, T0);
        round(&engine, &provider, T0 + 10_000);
        let sizes: Vec<usize> = provider
            .calls()
            .iter()
            .map(|(_, symbols)| symbols.len())
            .collect();
        assert_eq!(sizes, vec![20, 20, 5]);
    }
}
