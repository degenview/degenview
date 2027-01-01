//! What the engine knows of one market, in one record, and the rules that read it.
//!
//! A record is forgotten whole, `Config::idle_grace_ms` after the last sidebar stopped asking for
//! its market: a fact kept in it cannot outlive the others. What does outlive a market, or ends by
//! a clock of its own, is kept elsewhere: a pair's network (`Engine::networks`) and the look-ups
//! that are running (`DayChange`).

use super::Config;
use super::daily::DayReference;
use super::pace::FormulaTurn;
use crate::i18n::tr;
use crate::model::watchlist::quote::{Freshness, WatchlistQuote, confirmed_ms, evaluate_freshness};
use crate::service::provider_message::quote_message;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, InstrumentId, VenueSymbol};
use std::collections::{BTreeMap, HashMap};

/// The least time between two passes that forget idle markets.
const PRUNE_EVERY_MS: i64 = 5_000;

/// What a round's answer says of one market.
#[derive(Clone, Copy, Debug)]
pub enum Verdict<'a> {
    Priced(&'a SourceQuote),
    Failed(&'a ProviderError),
    /// The provider does not know the market, and answered for its neighbours.
    Unknown,
    /// Nothing, which is no word on the market.
    Silent,
}

/// The last price polled of a market: what its socket's ticks are compared with, and completed
/// from.
struct Poll {
    quote: SourceQuote,
    answered_ms: i64,
    /// No later poll came back without a price. One that did leaves the market's state unsaid.
    is_latest: bool,
}

pub struct KnownMarket {
    symbol: VenueSymbol,
    /// What its row shows, with the change as the exchange gives it, whatever `DayChange` measures
    /// for the book. `None` until something was heard of it.
    quote: Option<WatchlistQuote>,
    /// When its price was last confirmed, by an answer or a tick: what freshness is judged by.
    received_ms: Option<i64>,
    /// The provider did not know it: it is left out until then.
    rejected_until_ms: Option<i64>,
    /// Its network was looked up and not found.
    no_network: bool,
    /// Kept only where ticks are read against it: a source polled beside its socket, or whose
    /// ticks do not say whether the market is open.
    poll: Option<Poll>,
    /// When a market of a streamed source was first asked for.
    stream_wanted_ms: Option<i64>,
    /// The price a day ago its last tick gave, and when.
    stream_reference: Option<(f64, i64)>,
    /// Its previous daily close.
    day_reference: Option<DayReference>,
    /// A formula's turn to be asked; `None` for any other market.
    formula: Option<FormulaTurn>,
    /// When it was first found not to be asked for any more.
    idle_since_ms: Option<i64>,
}

impl KnownMarket {
    fn new(symbol: VenueSymbol) -> Self {
        Self {
            symbol,
            quote: None,
            received_ms: None,
            rejected_until_ms: None,
            no_network: false,
            poll: None,
            stream_wanted_ms: None,
            stream_reference: None,
            day_reference: None,
            formula: None,
            idle_since_ms: None,
        }
    }

    pub fn source(&self) -> DataSource {
        self.symbol.source()
    }

    pub fn quote(&self) -> Option<&WatchlistQuote> {
        self.quote.as_ref()
    }

    // MARK: Whether it is asked for

    pub fn is_rejected(&self, now: i64) -> bool {
        self.rejected_until_ms.is_some_and(|until| until > now)
    }

    pub fn want_stream(&mut self, now: i64) {
        self.stream_wanted_ms.get_or_insert(now);
    }

    /// Whether the socket left this market to REST, which fills a product the socket has not
    /// answered, and refreshes one it has gone quiet on, so a thin market's price never ages.
    pub fn is_quiet_on_its_socket(&self, config: &Config, now: i64) -> bool {
        match (self.received_ms, self.stream_wanted_ms) {
            (Some(last), _) => now - last >= config.stream_refresh_ms,
            (None, Some(since)) => now - since >= config.stream_fallback_delay_ms,
            (None, None) => false,
        }
    }

    /// Whether its network was looked up in vain: that is not done again while it is remembered.
    pub fn has_no_network(&self) -> bool {
        self.no_network
    }

    pub fn mark_no_network(&mut self) {
        self.no_network = true;
        self.quote = Some(unavailable(tr!("Couldn't find this pair's network")));
    }

    /// Takes a formula's turn if it is due.
    pub fn claim_formula(&mut self, now: i64) -> bool {
        let claimed = self.formula.get_or_insert_default().claim(now);
        if claimed && self.quote.is_none() {
            // An earlier request that was lost started the time it is forgotten after, which must
            // not take the answer to this one with it (`awaits_first_answer`).
            self.idle_since_ms = None;
        }
        claimed
    }

    /// The answer to a formula's request is in, `failure` being why it has no price.
    pub fn formula_answered(&mut self, failure: Option<&ProviderError>, config: &Config, now: i64) {
        if let Some(turn) = &mut self.formula {
            turn.answered(failure, config, now);
        }
    }

    // MARK: Its price

    pub fn mark_unsupported(&mut self, note: &str) {
        self.quote = Some(WatchlistQuote::unsupported(Some(note.to_owned())));
    }

    /// Takes what a round's answer says of it. `streamed` when its source's socket carries its
    /// prices too.
    pub fn take_answer(&mut self, verdict: Verdict<'_>, streamed: bool, config: &Config, now: i64) {
        if let Some(poll) = &mut self.poll {
            poll.is_latest = false;
        }
        let row = match verdict {
            Verdict::Priced(quote) => self.priced(quote.clone(), streamed, config, now),
            Verdict::Failed(failure) if failure.kind == ErrorKind::MissingKey => {
                WatchlistQuote::unsupported(Some(quote_message(failure)))
            }
            Verdict::Failed(failure) => self.last_price_or(&quote_message(failure)),
            Verdict::Unknown => {
                self.rejected_until_ms = Some(now + config.rejected_retry_ms);
                unavailable(tr!("The provider doesn't know this market"))
            }
            Verdict::Silent => self.last_price_or(tr!("The provider returned no quote")),
        };
        self.quote = Some(row);
    }

    fn priced(
        &mut self,
        mut quote: SourceQuote,
        streamed: bool,
        config: &Config,
        now: i64,
    ) -> WatchlistQuote {
        let source = self.source();
        // Ticks beside a poll only repeat what the poll read, and may be a day older.
        if streamed && quote.previous_day_price.is_none() && !source.polls_beside_its_stream() {
            quote.previous_day_price = self.recent_stream_reference(config, now);
        }
        let mut row = WatchlistQuote::from_source((self.symbol.as_str(), source), &quote, now);
        if quote.trade_time_unknown {
            row.timestamp_ms = self.traded_by(&quote);
        }
        self.received_ms = Some(now);
        self.rejected_until_ms = None;
        if source.polls_beside_its_stream() || source.ticks_lack_market_state() {
            self.poll = Some(Poll {
                quote,
                answered_ms: now,
                is_latest: true,
            });
        }
        row
    }

    /// The price a day ago its last tick gave, for a REST answer that gives none, while that tick
    /// is recent enough to still say what a day ago was.
    fn recent_stream_reference(&self, config: &Config, now: i64) -> Option<f64> {
        self.stream_reference
            .filter(|(_, taken)| now - taken <= config.stream_reference_ms)
            .map(|(price, _)| price)
    }

    /// A time by which `polled`'s price had traded, for an answer that does not give one: that of
    /// the same price already shown, else the poll before it where the price has moved since.
    fn traded_by(&self, polled: &SourceQuote) -> Option<i64> {
        let shown = self
            .quote
            .as_ref()
            .filter(|shown| shown.last == Some(polled.price))
            .and_then(|shown| shown.timestamp_ms);
        shown.or_else(|| {
            let before = &self.poll.as_ref()?.quote;
            before.timestamp_ms.filter(|_| before.price != polled.price)
        })
    }

    /// The last known price, marked stale; or an unavailable quote if there never was one.
    fn last_price_or(&self, note: &str) -> WatchlistQuote {
        match &self.quote {
            Some(last) if last.last.is_some() => last.with_freshness(Freshness::Stale),
            _ => unavailable(note),
        }
    }

    /// Takes its socket's `tick` for `product_id`, the market as the venue spells it. False for
    /// one that is not shown.
    pub fn take_tick(
        &mut self,
        product_id: &str,
        tick: SourceQuote,
        config: &Config,
        now: i64,
    ) -> bool {
        let Some(quote) = self.completed(tick, config, now) else {
            return false;
        };
        if let Some(reference) = quote.previous_day_price {
            self.stream_reference = Some((reference, now));
        }
        self.quote = Some(WatchlistQuote::from_source(
            (product_id, self.source()),
            &quote,
            now,
        ));
        self.received_ms = Some(now);
        true
    }

    /// A tick with what only its market's last poll says; `None` for one that is not shown.
    fn completed(&self, mut tick: SourceQuote, config: &Config, now: i64) -> Option<SourceQuote> {
        let source = self.source();
        if let Some(poll) = &self.poll {
            // The poll already saw it: it was queued while that ran and would roll the row back.
            if let (Some(traded), Some(polled)) = (tick.timestamp_ms, poll.quote.timestamp_ms)
                && traded < polled
            {
                return None;
            }
            if source.ticks_are_bare_trades()
                && now - poll.answered_ms <= config.stream_reference_ms
            {
                tick.previous_day_price = poll.quote.previous_day_price;
                tick.volume_24h = poll.quote.volume_24h;
                tick.volume_kind = poll.quote.volume_kind;
                // A trade is no word on the extended hours: keep the poll's price for them, or the
                // row would drop the price it was showing after hours — but only while it still
                // holds. The first regular trade of a new session must drop yesterday's, or the row
                // would keep showing yesterday's close as its own after the open.
                tick.extended = poll
                    .quote
                    .extended
                    .filter(|extended| extended.holds_at(now));
            }
        }
        if source.ticks_lack_market_state() {
            // Until a recent poll says how the market stands, a tick is not shown: a price
            // taken for an open market's may fill a paper order.
            let poll = self.poll.as_ref().filter(|poll| {
                poll.is_latest && now - poll.answered_ms <= config.stream_refresh_ms
            })?;
            tick.market_closed = poll.quote.market_closed;
        }
        Some(tick)
    }

    /// Downgrades a price whose window has passed since it was stamped; whether it did.
    pub fn age(&mut self, now: i64) -> bool {
        let source = self.source();
        let (Some(quote), Some(received)) = (&mut self.quote, self.received_ms) else {
            return false;
        };
        if !quote.freshness.is_current() {
            return false;
        }
        let confirmed = confirmed_ms(source, quote.timestamp_ms, received);
        let is_stale =
            evaluate_freshness((self.symbol.as_str(), source), confirmed, now) == Freshness::Stale;
        if is_stale {
            quote.freshness = Freshness::Stale;
        }
        is_stale
    }

    // MARK: Its previous daily close

    pub fn day_reference(&self) -> Option<&DayReference> {
        self.day_reference.as_ref()
    }

    pub fn set_day_reference(&mut self, found: DayReference) {
        self.day_reference = Some(found);
    }

    // MARK: Forgetting

    /// A formula whose first answer is still out: there is nothing to forget yet, and the answer
    /// starts its time.
    fn awaits_first_answer(&self, now: i64) -> bool {
        self.quote.is_none() && self.formula.is_some_and(|turn| turn.is_out(now))
    }

    /// Notes whether the market is still asked for; true once it has gone unasked for too long.
    fn note_demand(&mut self, wanted: bool, config: &Config, now: i64) -> bool {
        if wanted || self.awaits_first_answer(now) {
            self.idle_since_ms = None;
            return false;
        }
        now - *self.idle_since_ms.get_or_insert(now) > config.idle_grace_ms
    }
}

fn unavailable(note: &str) -> WatchlistQuote {
    WatchlistQuote {
        freshness: Freshness::Unavailable,
        note: Some(note.to_owned()),
        ..WatchlistQuote::default()
    }
}

/// The markets the engine remembers, by instrument key.
pub struct KnownMarkets {
    markets: HashMap<String, KnownMarket>,
    last_prune_ms: i64,
}

impl Default for KnownMarkets {
    fn default() -> Self {
        Self {
            markets: HashMap::new(),
            last_prune_ms: i64::MIN / 2,
        }
    }
}

impl KnownMarkets {
    pub fn get(&self, key: &str) -> Option<&KnownMarket> {
        self.markets.get(key)
    }

    /// Whether anything was heard of the market, a failure included.
    pub fn is_heard_of(&self, key: &str) -> bool {
        self.get(key).is_some_and(|market| market.quote.is_some())
    }

    /// The record filed under `key`, the instrument key of `symbol`.
    pub fn entry(&mut self, key: &str, symbol: &VenueSymbol) -> &mut KnownMarket {
        self.markets
            .entry(key.to_owned())
            .or_insert_with(|| KnownMarket::new(symbol.clone()))
    }

    pub fn of(&mut self, instrument: &InstrumentId) -> &mut KnownMarket {
        self.entry(&instrument.key(), &instrument.venue_symbol())
    }

    /// Every market something was heard of.
    pub fn heard_of(&self) -> impl Iterator<Item = (&String, &KnownMarket)> {
        self.markets
            .iter()
            .filter(|(_, market)| market.quote.is_some())
    }

    /// Downgrades the prices whose window has passed; the keys of those it did.
    pub fn age(&mut self, now: i64) -> Vec<String> {
        self.markets
            .iter_mut()
            .filter_map(|(key, market)| market.age(now).then(|| key.clone()))
            .collect()
    }

    /// Forgets the markets nobody has asked for during the grace period; their keys. Without this
    /// a long session that imports, deletes and browses many markets only ever grows, and a
    /// market that returns hours later would show an hours-old price at once.
    pub fn forget_idle(
        &mut self,
        wanted: &BTreeMap<String, InstrumentId>,
        config: &Config,
        now: i64,
    ) -> Vec<String> {
        // Reconciling and planning are frequent; forgetting is not urgent.
        if now - self.last_prune_ms < PRUNE_EVERY_MS {
            return Vec::new();
        }
        self.last_prune_ms = now;
        self.markets
            .extract_if(|key, market| market.note_demand(wanted.contains_key(key), config, now))
            .map(|(key, _)| key)
            .collect()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.markets.len()
    }
}
