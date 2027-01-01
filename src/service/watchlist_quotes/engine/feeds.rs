//! How each source's prices reach the engine: what its provider offers for each listing, and the
//! markets each source's ticker socket carries. Nothing here is of one market, so nothing here is
//! forgotten with one.

use super::super::provider::{QuoteProvider, Supply};
use super::pace::ListingPace;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing, VenueSymbol};
use std::collections::HashMap;

struct ListingFeed {
    supply: Supply,
    pace: ListingPace,
}

/// Every listing there is: how its prices are had, and when it is asked next.
pub struct Listings(HashMap<Listing, ListingFeed>);

impl Listings {
    pub fn new(provider: &dyn QuoteProvider) -> Self {
        let feed = |listing| {
            let feed = ListingFeed {
                supply: provider.supply(listing),
                pace: ListingPace::default(),
            };
            (listing, feed)
        };
        Self(
            DataSource::ALL
                .into_iter()
                .flat_map(|source| {
                    [Market::Spot, Market::Perpetual].map(|market| Listing::new(source, market))
                })
                .map(feed)
                .collect(),
        )
    }

    /// Reads again how the provider gets each listing's prices.
    pub fn refresh(&mut self, provider: &dyn QuoteProvider) {
        for (listing, feed) in &mut self.0 {
            feed.supply = provider.supply(*listing);
        }
    }

    pub fn supply(&self, listing: Listing) -> Supply {
        self.0[&listing].supply
    }

    pub fn pace(&self, listing: Listing) -> &ListingPace {
        &self.0[&listing].pace
    }

    pub fn pace_mut(&mut self, listing: Listing) -> &mut ListingPace {
        let feed = self.0.get_mut(&listing);
        &mut feed.expect("every listing has a feed").pace
    }
}

/// The markets of one source's socket, each with the instrument key whose price it is.
pub type Products = HashMap<VenueSymbol, String>;

#[derive(Default)]
struct Socket {
    /// Whether its trades come from the shared trade socket, for the selected row only, not every
    /// visible market (`QuoteStream::named_only`).
    named_only: bool,
    products: Products,
}

/// Every source there is, with a socket or without.
pub struct Sockets(HashMap<DataSource, Socket>);

impl Sockets {
    pub fn new(provider: &dyn QuoteProvider) -> Self {
        let sockets = DataSource::ALL.map(|source| (source, Socket::default()));
        let mut sockets = Self(sockets.into_iter().collect());
        sockets.refresh(provider);
        sockets
    }

    /// Reads again which sources are on the shared trade socket.
    pub fn refresh(&mut self, provider: &dyn QuoteProvider) {
        for (source, socket) in &mut self.0 {
            socket.named_only = provider.named_only(*source);
        }
    }

    pub fn is_named_only(&self, source: DataSource) -> bool {
        self.0[&source].named_only
    }

    /// The sockets carry `streams` from now on, and nothing else.
    pub fn carry(&mut self, mut streams: HashMap<DataSource, Products>) {
        for (source, socket) in &mut self.0 {
            socket.products = streams.remove(source).unwrap_or_default();
        }
    }

    pub fn products(&self, source: DataSource) -> &Products {
        &self.0[&source].products
    }
}
