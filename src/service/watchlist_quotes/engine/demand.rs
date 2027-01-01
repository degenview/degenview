//! Who needs which markets: the sidebars and the other consumers of the engine, and how long a
//! sidebar's demand lasts.

use degenview_market_core::InstrumentId;
use std::collections::{BTreeMap, HashMap, HashSet};

/// How long a sidebar's demand lasts without being renewed. A sidebar draws every
/// frame it is on screen; one on a background tab or in a hidden or covered window
/// draws none, so its demand lapses instead of polling for nobody.
pub const SIDEBAR_LEASE_MS: i64 = 3_000;

struct Consumer {
    instruments: BTreeMap<String, InstrumentId>,
    active: bool,
    /// Demand that lapses unless renewed (see `SIDEBAR_LEASE_MS`).
    leased: bool,
    /// When the consumer last asked.
    seen_ms: i64,
    /// The market it has selected, by instrument key: the only one of a source whose socket
    /// (`QuoteStream::named_only`) streams for the watchlist.
    focus: Option<String>,
}

impl Consumer {
    fn unrenewed_for(&self, age_ms: i64, now: i64) -> bool {
        self.leased && self.active && now - self.seen_ms > age_ms
    }
}

/// What every consumer needs, by consumer. The methods that change it say whether what is needed
/// may have changed with it.
#[derive(Default)]
pub struct Demand {
    consumers: HashMap<u64, Consumer>,
}

impl Demand {
    /// What `consumer` needs now; `leased` demand lapses unless it is renewed.
    pub fn put(
        &mut self,
        consumer: u64,
        instruments: Vec<InstrumentId>,
        active: bool,
        leased: bool,
        now: i64,
    ) -> bool {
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
            return false;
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
                focus,
            },
        );
        true
    }

    /// The market `consumer` has selected.
    pub fn set_focus(&mut self, consumer: u64, focus: Option<&InstrumentId>) -> bool {
        let Some(held) = self.consumers.get_mut(&consumer) else {
            return false;
        };
        let focus = focus.map(InstrumentId::key);
        if held.focus == focus {
            return false;
        }
        held.focus = focus;
        true
    }

    pub fn release(&mut self, consumer: u64) {
        self.consumers.remove(&consumer);
    }

    /// Silences leased consumers that stopped asking. They keep their place and wake when they
    /// ask again.
    pub fn expire_leases(&mut self, now: i64) -> bool {
        let mut expired = false;
        for consumer in self.consumers.values_mut() {
            if consumer.unrenewed_for(SIDEBAR_LEASE_MS, now) {
                consumer.active = false;
                expired = true;
            }
        }
        expired
    }

    /// Whether a leased consumer is half way to lapsing.
    pub fn lease_aging(&self, now: i64) -> bool {
        self.consumers
            .values()
            .any(|consumer| consumer.unrenewed_for(SIDEBAR_LEASE_MS / 2, now))
    }

    fn active(&self) -> impl Iterator<Item = &Consumer> {
        self.consumers.values().filter(|consumer| consumer.active)
    }

    /// Every market an active consumer needs, once each, by instrument key.
    pub fn wanted(&self) -> BTreeMap<String, InstrumentId> {
        let mut wanted = BTreeMap::new();
        for (key, instrument) in self.active().flat_map(|consumer| &consumer.instruments) {
            wanted
                .entry(key.clone())
                .or_insert_with(|| instrument.clone());
        }
        wanted
    }

    /// The markets active consumers have selected, by instrument key.
    pub fn focused(&self) -> HashSet<String> {
        self.active()
            .filter_map(|consumer| consumer.focus.clone())
            .collect()
    }

    pub fn is_any(&self) -> bool {
        self.active()
            .any(|consumer| !consumer.instruments.is_empty())
    }

    #[cfg(test)]
    pub fn count(&self, key: &str) -> usize {
        self.active()
            .filter(|consumer| consumer.instruments.contains_key(key))
            .count()
    }
}
