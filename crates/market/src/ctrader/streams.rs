//! Live candles and watchlist prices: each feed is a thread that follows symbols on the shared
//! session, and follows them again when the login or the list changes.

use super::CTrader;
use super::quotes::{MarketKey, quote};
use super::session::{Spot, Subscription, Watch};
use super::wire::{decode_live_trendbar, period_name, price};
use crate::venue::streams::{
    CandleFeed, CandleStream, QuoteFeed, QuoteStream, QuoteTask, StreamTick,
};
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::CTrader)];
const WAIT: Duration = Duration::from_millis(100);
/// How often a feed looks whether the saved login is still the one it follows with.
const RECHECK: Duration = Duration::from_secs(1);
/// How long a feed leaves a login or a symbol list that failed.
const RETRY: Duration = Duration::from_secs(10);
/// How long before a price a day ago that could not be read is asked for again.
const REFERENCE_RETRY: Duration = Duration::from_secs(60);

/// The symbols a feed follows: ids and the names the app knows them by.
struct Following {
    watch: Watch,
    login: CTraderCredentials,
    account: u64,
    names: HashMap<i64, String>,
    revision: u64,
}

/// What a feed does with the session: told apart from the loop that keeps it following.
trait Feed {
    /// The symbols wanted, and a number that moves when they do.
    fn wanted(&self) -> (u64, Vec<VenueSymbol>);

    fn subscription(&self, symbol_id: i64) -> Subscription;

    /// `false` ends the feed.
    fn price(&mut self, following: &Following, name: &str, spot: &Spot) -> bool;

    /// Called after each wait, with or without a price. `false` ends the feed.
    fn upkeep(&mut self, _following: &Following) -> bool {
        true
    }
}

impl CTrader {
    /// Resolves `wanted` for the saved login and follows it, keeping `previous`'s watch while
    /// the login is the same.
    fn following(&self, previous: Option<Following>, feed: &impl Feed) -> Option<Following> {
        let login = self.login().ok()?;
        let account = self.client.account(&login).ok()?;
        let symbols = self.symbols(&login).ok()?;
        let (revision, wanted) = feed.wanted();
        let names: HashMap<i64, String> = wanted
            .iter()
            .filter_map(|symbol| {
                symbols
                    .iter()
                    .find(|entry| entry.name.eq_ignore_ascii_case(symbol.as_str()))
            })
            .map(|entry| (entry.symbol_id, entry.name.clone()))
            .collect();
        let watch = previous
            .map(|following| following.watch)
            .filter(|watch| watch.serves(&login))
            .unwrap_or_else(|| self.client.watch(&login));
        watch.follow(names.keys().map(|id| feed.subscription(*id)).collect());
        Some(Following {
            watch,
            login,
            account,
            names,
            revision,
        })
    }

    fn follow(&self, shutdown: &AtomicBool, feed: &mut impl Feed) {
        let mut following: Option<Following> = None;
        let mut checked: Option<Instant> = None;
        let mut failed: Option<Instant> = None;
        while !shutdown.load(Ordering::Acquire) {
            let due = checked.is_none_or(|at| at.elapsed() >= RECHECK);
            let moved = following
                .as_ref()
                .is_some_and(|following| following.revision != feed.wanted().0);
            if due || moved {
                checked = Some(Instant::now());
                let current = !moved
                    && following.as_ref().is_some_and(|following| {
                        self.login()
                            .is_ok_and(|login| following.watch.serves(&login))
                    });
                if !current && (moved || failed.is_none_or(|at| at.elapsed() >= RETRY)) {
                    following = self.following(following.take(), feed);
                    failed = following.is_none().then(Instant::now);
                }
            }
            let Some(active) = &following else {
                std::thread::sleep(WAIT);
                continue;
            };
            let go_on = match active.watch.next(WAIT) {
                Ok(Some(spot)) => {
                    let wanted = active.names.get(&spot.symbol_id);
                    wanted.is_none_or(|name| feed.price(active, name, &spot)) && feed.upkeep(active)
                }
                Ok(None) => feed.upkeep(active),
                Err(_) => {
                    following = None;
                    true
                }
            };
            if !go_on {
                return;
            }
        }
    }
}

struct Candles<'a> {
    symbols: Vec<VenueSymbol>,
    base: Timeframe,
    period: &'static str,
    emit: &'a mut dyn FnMut(String, degenview_market_core::Kline),
}

impl Feed for Candles<'_> {
    fn wanted(&self) -> (u64, Vec<VenueSymbol>) {
        (0, self.symbols.clone())
    }

    fn subscription(&self, symbol_id: i64) -> Subscription {
        Subscription::Trendbars(symbol_id, self.period)
    }

    fn price(&mut self, _: &Following, name: &str, spot: &Spot) -> bool {
        for raw in &spot.trendbars {
            if let Some(kline) = decode_live_trendbar(raw, spot.bid, self.base) {
                (self.emit)(name.to_owned(), kline);
            }
        }
        true
    }
}

impl CandleStream for CTrader {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleFeed> {
        let period = period_name(base)?;
        let venue = self.clone();
        let symbols = symbols.to_vec();
        Some(CandleFeed::Task(Box::new(move |shutdown, emit| {
            let mut feed = Candles {
                symbols,
                base,
                period,
                emit,
            };
            venue.follow(shutdown, &mut feed);
        })))
    }
}

struct Ticker {
    venue: CTrader,
    /// The products wanted and how many times they were set.
    products: Mutex<(u64, Vec<VenueSymbol>)>,
}

struct Quotes<'a> {
    ticker: &'a Ticker,
    /// When each price a day ago was last asked for.
    asked: HashMap<MarketKey, Instant>,
    emit: &'a mut dyn FnMut(StreamTick) -> bool,
}

impl Quotes<'_> {
    fn tick(&mut self, following: &Following, name: &str, spot: &Spot) -> bool {
        let Some(bid) = spot.bid else {
            return true;
        };
        let venue = &self.ticker.venue;
        let now = venue.clock.now_ms();
        let reference = venue
            .day_ago
            .current((following.account, spot.symbol_id), now);
        (self.emit)(StreamTick {
            source: DataSource::CTrader,
            product_id: name.to_owned(),
            quote: quote(
                price(bid as i64),
                reference.flatten(),
                spot.timestamp_ms.unwrap_or(now),
            ),
        })
    }
}

impl Feed for Quotes<'_> {
    fn wanted(&self) -> (u64, Vec<VenueSymbol>) {
        lock(&self.ticker.products).clone()
    }

    fn subscription(&self, symbol_id: i64) -> Subscription {
        Subscription::Spots(symbol_id)
    }

    fn price(&mut self, following: &Following, name: &str, spot: &Spot) -> bool {
        self.tick(following, name, spot)
    }

    /// A streamed market is not polled, so the feed reads its price a day ago itself, one at a
    /// time, and prices it again with it.
    fn upkeep(&mut self, following: &Following) -> bool {
        let venue = &self.ticker.venue;
        let now = venue.clock.now_ms();
        let wanted = following.names.iter().find(|(id, _)| {
            let key = (following.account, **id);
            venue.day_ago.current(key, now).is_none()
                && self
                    .asked
                    .get(&key)
                    .is_none_or(|at| at.elapsed() >= REFERENCE_RETRY)
        });
        let Some((&symbol_id, name)) = wanted else {
            return true;
        };
        let key = (following.account, symbol_id);
        self.asked.insert(key, Instant::now());
        venue.read_day_ago(&following.login, key, now);
        match venue.client.spot(&following.login, symbol_id) {
            Some(spot) => self.tick(following, name, &spot),
            None => true,
        }
    }
}

impl QuoteTask for Ticker {
    fn run(&self, shutdown: &AtomicBool, emit: &mut dyn FnMut(StreamTick) -> bool) {
        let mut feed = Quotes {
            ticker: self,
            asked: HashMap::new(),
            emit,
        };
        self.venue.follow(shutdown, &mut feed);
    }

    fn retarget(&self, products: &[VenueSymbol]) {
        let mut wanted = lock(&self.products);
        wanted.0 += 1;
        wanted.1 = products.to_vec();
    }
}

impl QuoteStream for CTrader {
    fn open(&self, products: &[VenueSymbol]) -> QuoteFeed {
        QuoteFeed::Task(Arc::new(Ticker {
            venue: self.clone(),
            products: Mutex::new((0, products.to_vec())),
        }))
    }
}
