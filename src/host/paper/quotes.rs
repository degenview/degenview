//! Paper prices from the app's quote feed: for the orders and positions no chart on screen prices
//! (theirs is on a hidden tab, or not open at all), and for an order placed over MCP.
//!
//! The app owns the feed's demand and runs [`PaperQuotes::tick`] on its own loop, so a working
//! order is watched whichever tab is in front. Only markets this Mac holds something on are asked
//! for: a chart on a hidden tab costs nothing here. A chart on screen comes first, as its price is
//! streamed or just fetched while the feed's may be a round old. Markets whose provider counts
//! every request against a day's allowance are left to their charts.
//!
//! A price carries a time it is no older than ([`WatchlistQuoteBook::received_ms`]), never the time
//! it is read. So the host can tell that it is older than one it already used, and the engine that it
//! is older than the order it would fill, or too old to fill anything.

use super::PaperHost;
use crate::model::paper::engine::QUOTE_MAX_AGE_MS;
use crate::model::paper::{PaperInstrument, PaperQuote};
use crate::model::watchlist::quote::{
    Freshness, WatchlistQuote, confirmed_ms, evaluate_freshness, is_shut,
};
use crate::service::watchlist_quotes::{QuoteOwner, WatchlistQuoteBook, WatchlistQuoteCoordinator};
use degenview_market_core::InstrumentId;
use std::collections::BTreeMap;

/// The least time between two prices of one instrument: a busy feed moves many times a second.
const FLUSH_MS: i64 = 500;

/// How old the feed's price may be for a new order to be judged on it without asking for the next.
const NEW_MS: i64 = 5_000;

/// How long after a market shuts its price may still change: the closing auction's comes some
/// minutes after the last trade.
const CLOSE_SETTLES_MS: i64 = 20 * 60_000;

/// An instrument the feed prices.
struct Followed {
    market: InstrumentId,
    /// When the host was last given a price of it.
    sent_ms: Option<i64>,
    /// The time the feed's newest price of it is no older than. Kept here, as the feed forgets a
    /// market it is not asked for.
    received_ms: Option<i64>,
}

impl Followed {
    /// Whether nothing more is to come from the market for now: it is shut, and a price was given
    /// long enough after it shut to be its close.
    fn has_closed(&self, now_ms: i64) -> bool {
        let market = (self.market.symbol.as_str(), self.market.source);
        is_shut(market, now_ms)
            && self
                .received_ms
                .is_some_and(|received_ms| is_shut(market, received_ms - CLOSE_SETTLES_MS))
    }
}

/// Prices the paper host's orders and positions from the app's quote feed.
pub struct PaperQuotes {
    book: WatchlistQuoteBook,
    coordinator: WatchlistQuoteCoordinator,
    /// The host's revision `followed` was made for.
    revision: Option<u64>,
    /// By paper instrument key.
    followed: BTreeMap<String, Followed>,
    /// The markets the feed was last asked for.
    asked: Vec<InstrumentId>,
}

impl PaperQuotes {
    pub fn new(book: WatchlistQuoteBook, coordinator: WatchlistQuoteCoordinator) -> Self {
        Self {
            book,
            coordinator,
            revision: None,
            followed: BTreeMap::new(),
            asked: Vec::new(),
        }
    }

    /// Asks for the markets the host holds a working order or a position on, and gives it their
    /// prices. Left out are those a chart on screen prices, and those that are shut, from when
    /// their close has come (`CLOSE_SETTLES_MS` after they shut): nothing fills there, the close
    /// stays the mark, and they are asked for again when they open.
    pub fn tick(&mut self, host: &mut PaperHost, now_ms: i64) {
        if self.revision != Some(host.revision()) {
            self.revision = Some(host.revision());
            self.follow(host);
        }
        let mut wanted = Vec::new();
        for (key, followed) in &mut self.followed {
            if host.charted_quote(key, now_ms).is_some() {
                continue;
            }
            let received_ms = self.book.received_ms(&followed.market);
            followed.received_ms = received_ms.or(followed.received_ms);
            if !followed.has_closed(now_ms) {
                wanted.push(followed.market.clone());
            }
            let is_flushed = followed
                .sent_ms
                .is_some_and(|sent_ms| (0..FLUSH_MS).contains(&(now_ms - sent_ms)));
            if !is_flushed
                && let Some(quote) = book_quote(key.clone(), &followed.market, &self.book, now_ms)
                && host.take_standing(quote)
            {
                followed.sent_ms = Some(now_ms);
            }
        }
        self.ask(wanted);
    }

    fn follow(&mut self, host: &PaperHost) {
        let mut before = std::mem::take(&mut self.followed);
        for instrument in host.tracked() {
            let PaperInstrument { source, symbol, .. } = instrument;
            // A row of an early build has no symbol of its own, and some of what one could once
            // trade has no price. A position held for days would spend the allowance of a source
            // that counts its requests.
            if symbol.is_empty() || !source.has_tradable_price_of(symbol) || source.spends_credits()
            {
                continue;
            }
            if self.followed.contains_key(&instrument.key) {
                continue;
            }
            let followed = before.remove(&instrument.key).unwrap_or_else(|| Followed {
                market: InstrumentId::new(*source, symbol.as_str()),
                sent_ms: None,
                received_ms: None,
            });
            self.followed.insert(instrument.key.clone(), followed);
        }
    }

    fn ask(&mut self, wanted: Vec<InstrumentId>) {
        if wanted == self.asked {
            return;
        }
        let owner = QuoteOwner::PaperFeed.id();
        if wanted.is_empty() {
            self.coordinator.release(owner);
        } else {
            self.coordinator.set_demand(owner, wanted.clone(), true);
        }
        self.asked = wanted;
    }
}

impl PaperHost {
    /// Takes the price `instrument` has now, for an order about to be placed: that of a chart on
    /// screen, else the feed's. Nothing may have been held on it until now, so the host may have
    /// none or an old one.
    pub fn price_now(
        &mut self,
        instrument: &PaperInstrument,
        book: &WatchlistQuoteBook,
        now_ms: i64,
    ) {
        let quote = match self.charted_quote(&instrument.key, now_ms) {
            Some(charted) => Some(charted.clone()),
            None => {
                let market = InstrumentId::new(instrument.source, instrument.symbol.as_str());
                book_quote(instrument.key.clone(), &market, book, now_ms)
            }
        };
        if let Some(quote) = quote {
            self.take_standing(quote);
        }
    }

    /// Whether there is no price of the instrument an order may be judged on as it is placed: none
    /// of a chart on screen, and none the feed gave a moment ago.
    pub fn lacks_new_price(&self, instrument_key: &str, now_ms: i64) -> bool {
        self.charted_quote(instrument_key, now_ms).is_none()
            && self
                .snapshot()
                .quotes
                .get(instrument_key)
                .is_none_or(|quote| now_ms - quote.timestamp > NEW_MS)
    }

    /// How old the price an order over MCP is judged on may be: a chart on screen has it, or the
    /// feed gave it a moment ago.
    pub fn judged_within(&self, instrument_key: &str, now_ms: i64) -> i64 {
        if self.lacks_new_price(instrument_key, now_ms) {
            NEW_MS
        } else {
            QUOTE_MAX_AGE_MS
        }
    }

    /// Takes a price that came some time ago, if it says anything new: not the one the host holds,
    /// nor one older than that. Whether it was taken.
    fn take_standing(&mut self, quote: PaperQuote) -> bool {
        let is_held = self.snapshot().quotes.get(&quote.instrument_key) == Some(&quote);
        if is_held || self.is_outdated(&quote) {
            return false;
        }
        // The host keeps its last error for the panel to show.
        let _ = self.process_quote(quote);
        true
    }
}

/// The quote the feed's price of `market` is worth to the paper engine, or `None` when it must not
/// be traded on.
pub fn book_quote(
    instrument_key: String,
    market: &InstrumentId,
    book: &WatchlistQuoteBook,
    now_ms: i64,
) -> Option<PaperQuote> {
    let received_ms = book.received_ms(market)?;
    snapshot_quote(
        instrument_key,
        market,
        (&book.get(market)?, received_ms),
        now_ms,
    )
}

/// A paper quote from a snapshot of the market and the time its price is no older than. Withheld
/// unless the snapshot is current, by its label and by its age now: the label is of when the feed
/// last judged it, which may be from before the computer slept. It is stamped with that time, or
/// with its tick's where a price is only as new as that
/// ([`degenview_market_core::DataSource::prices_age_from_their_tick`]).
fn snapshot_quote(
    instrument_key: String,
    market: &InstrumentId,
    (snapshot, received_ms): (&WatchlistQuote, i64),
    now_ms: i64,
) -> Option<PaperQuote> {
    let source = market.source;
    let named = (market.symbol.as_str(), source);
    let last = snapshot
        .last
        .filter(|price| price.is_finite() && *price > 0.0)?;
    let confirmed = confirmed_ms(source, snapshot.timestamp_ms, received_ms);
    if evaluate_freshness(named, confirmed, now_ms) == Freshness::Stale {
        return None;
    }
    let is_market_open = match snapshot.freshness {
        // The label is of when the quote arrived: the market may have stopped since.
        Freshness::Live => !is_shut(named, now_ms),
        Freshness::MarketClosed => false,
        _ => return None,
    };
    let timestamp = snapshot
        .timestamp_ms
        .filter(|_| source.prices_age_from_their_tick())
        .map_or(received_ms, |tick_ms| tick_ms.min(received_ms));
    Some(PaperQuote {
        instrument_key,
        bid: None,
        ask: None,
        last: Some(last),
        timestamp,
        is_market_open,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::paper::CHARTED_MS;
    use crate::model::paper::{
        PaperAccountSettings, PaperCurrency, PaperOrderRequest, PaperOrderSide, PaperOrderStatus,
        PaperOrderType, PaperTimeInForce,
    };
    use crate::service::watchlist_quotes::{Config, QuoteProvider, Supply};
    use crate::store::Store;
    use degenview_market::error::ProviderError;
    use degenview_market::venue::quotes::{Outcome, QuoteRequest};
    use degenview_market_core::{DataSource, Listing};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// Answers nothing: the tests write the book themselves.
    struct Silent;

    impl QuoteProvider for Silent {
        fn supply(&self, _: Listing) -> Supply {
            Supply::Polled
        }

        fn quotes(&self, _: Listing, _: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
            Ok(Outcome::from_quotes(HashMap::new()))
        }

        fn batch_size(&self, _: Listing) -> usize {
            usize::MAX
        }

        fn resolve_chain(&self, _: DataSource, _: &str) -> Option<String> {
            None
        }
    }

    struct Rig {
        host: PaperHost,
        account_id: u64,
        book: WatchlistQuoteBook,
        coordinator: WatchlistQuoteCoordinator,
        quotes: PaperQuotes,
        now_ms: i64,
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
            let mut host = PaperHost::load(store);
            let account_id = host
                .create_account(
                    "Main",
                    PaperCurrency::Usd,
                    100_000.0,
                    PaperAccountSettings::default(),
                )
                .expect("account");
            // The coordinator writes to a book of its own, so what a test wrote stays.
            let coordinator = WatchlistQuoteCoordinator::with_provider(
                WatchlistQuoteBook::default(),
                Arc::new(|| {}),
                Arc::new(Silent),
                Config::default(),
            );
            let book = WatchlistQuoteBook::default();
            Self {
                host,
                account_id,
                quotes: PaperQuotes::new(book.clone(), coordinator.clone()),
                book,
                coordinator,
                now_ms: crate::clock::now_ms(),
            }
        }

        fn quoted(&self, last: f64, received_ms: i64) {
            let key = btc().key();
            let quote = snapshot(Some(last), Freshness::Live);
            self.book.apply(HashMap::from([(key.clone(), quote)]));
            self.book.note_received([(key, received_ms)]);
        }

        fn request(&self, kind: PaperOrderType, limit_price: Option<f64>) -> PaperOrderRequest {
            PaperOrderRequest {
                account_id: self.account_id,
                instrument: instrument(),
                side: PaperOrderSide::Buy,
                kind,
                quantity: 1.0,
                limit_price,
                stop_price: None,
                time_in_force: PaperTimeInForce::GoodTilCanceled,
                take_profit: None,
                stop_loss: None,
            }
        }

        /// Places an order now; `now_ms` is the time after it.
        fn order(&mut self, kind: PaperOrderType, limit_price: Option<f64>) -> PaperOrderStatus {
            let request = self.request(kind, limit_price);
            let _ = self.host.submit(request);
            self.now_ms = crate::clock::now_ms() + 1;
            self.last_status()
        }

        fn last_status(&self) -> PaperOrderStatus {
            self.host.snapshot().orders.last().expect("an order").status
        }

        fn tick(&mut self, after_ms: i64) {
            self.quotes.tick(&mut self.host, self.now_ms + after_ms);
        }

        fn mark(&self) -> Option<f64> {
            let quotes = &self.host.snapshot().quotes;
            quotes.get(&instrument().key).and_then(|quote| quote.last)
        }

        fn charted(&mut self, last: f64, timestamp: i64, now_ms: i64) {
            let quote = PaperQuote {
                instrument_key: instrument().key,
                bid: None,
                ask: None,
                last: Some(last),
                timestamp,
                is_market_open: true,
            };
            self.host.note_charted(&quote, now_ms);
            let _ = self.host.process_quote(quote);
        }
    }

    fn btc() -> InstrumentId {
        InstrumentId::new(DataSource::Binance, "BTCUSDT")
    }

    fn instrument() -> PaperInstrument {
        PaperInstrument::chart("BTCUSDT", "BTCUSDT", DataSource::Binance)
    }

    fn snapshot(last: Option<f64>, freshness: Freshness) -> WatchlistQuote {
        WatchlistQuote {
            last,
            freshness,
            ..WatchlistQuote::default()
        }
    }

    /// Puts a price of AAPL in the feed, given at `at_ms`.
    fn share_quoted(rig: &Rig, last: f64, freshness: Freshness, at_ms: i64) {
        let quote = snapshot(Some(last), freshness);
        rig.book.apply(HashMap::from([(aapl().key(), quote)]));
        rig.book.note_received([(aapl().key(), at_ms)]);
    }

    fn holding_a_share_order() -> Rig {
        let mut rig = Rig::new();
        let request = PaperOrderRequest {
            instrument: PaperInstrument::chart("AAPL", "AAPL", DataSource::Alpaca),
            ..rig.request(PaperOrderType::Limit, Some(50.0))
        };
        rig.host.submit(request).expect("accepted");
        rig
    }

    #[test]
    fn a_shut_market_is_asked_for_until_its_close_has_come() {
        // Friday 2026-10-30, 16:00 in New York.
        const CLOSE: i64 = 1_793_390_400_000;
        const MONDAY_NOON: i64 = CLOSE + 69 * 3_600_000;
        const MINUTE: i64 = 60_000;
        let mut rig = holding_a_share_order();
        let key = PaperInstrument::chart("AAPL", "AAPL", DataSource::Alpaca).key;

        share_quoted(&rig, 200.0, Freshness::Live, CLOSE - 1_000);
        rig.quotes.tick(&mut rig.host, CLOSE + 1_000);
        assert!(
            rig.coordinator.has_subscriptions(),
            "that is the last trade"
        );
        assert!(!rig.host.snapshot().quotes[&key].is_market_open);
        // The auction's price.
        let settled = CLOSE + 21 * MINUTE;
        share_quoted(&rig, 201.5, Freshness::MarketClosed, settled);
        rig.quotes.tick(&mut rig.host, settled);
        assert_eq!(rig.host.snapshot().quotes[&key].last, Some(201.5));
        assert!(!rig.coordinator.has_subscriptions());
        // Nor is it asked for again once the feed has forgotten it.
        rig.book.remove(&[aapl().key()]);
        rig.quotes.tick(&mut rig.host, settled + 30 * MINUTE);
        assert!(!rig.coordinator.has_subscriptions());

        rig.quotes.tick(&mut rig.host, MONDAY_NOON);
        assert!(rig.coordinator.has_subscriptions());
    }

    #[test]
    fn a_market_first_seen_shut_is_asked_for_until_it_has_a_mark() {
        const SUNDAY: i64 = 1_793_491_200_000;
        let mut rig = holding_a_share_order();
        rig.quotes.tick(&mut rig.host, SUNDAY);
        assert!(rig.coordinator.has_subscriptions());
        share_quoted(&rig, 200.0, Freshness::MarketClosed, SUNDAY);
        rig.quotes.tick(&mut rig.host, SUNDAY + 1);
        assert!(!rig.coordinator.has_subscriptions());
    }

    #[test]
    fn a_market_whose_requests_are_credits_is_left_to_its_charts() {
        let mut rig = Rig::new();
        let request = PaperOrderRequest {
            instrument: PaperInstrument::chart("AAPL", "AAPL", DataSource::TwelveData),
            ..rig.request(PaperOrderType::Limit, Some(50.0))
        };
        rig.host.submit(request).expect("accepted");
        rig.tick(0);
        assert!(!rig.coordinator.has_subscriptions());
    }

    #[test]
    fn a_chart_whose_price_is_too_old_to_fill_anything_leaves_its_market_to_the_feed() {
        let mut rig = Rig::new();
        rig.order(PaperOrderType::Limit, Some(50.0));
        let now = rig.now_ms + 40_000;
        rig.charted(60.0, now - 31_000, now);
        rig.quoted(49.0, now);
        rig.tick(40_000);
        assert!(rig.coordinator.has_subscriptions());
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);
    }

    #[test]
    fn a_resting_order_fills_with_no_chart_of_its_market_on_screen() {
        let mut rig = Rig::new();
        rig.tick(0);
        assert!(
            !rig.coordinator.has_subscriptions(),
            "nothing held, nothing asked for"
        );
        rig.order(PaperOrderType::Limit, Some(50.0));

        rig.quoted(60.0, rig.now_ms);
        rig.tick(0);
        assert!(rig.coordinator.has_subscriptions());
        assert_eq!(rig.mark(), Some(60.0));
        assert_eq!(rig.last_status(), PaperOrderStatus::Working);

        rig.quoted(49.0, rig.now_ms + FLUSH_MS);
        rig.tick(FLUSH_MS);
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);

        // The position it opened is marked, and followed until it is closed.
        rig.quoted(70.0, rig.now_ms + 2 * FLUSH_MS);
        rig.tick(2 * FLUSH_MS);
        assert_eq!(rig.mark(), Some(70.0));
        rig.host
            .close_position(rig.account_id, &instrument().key)
            .expect("closed");
        rig.tick(3 * FLUSH_MS);
        assert!(!rig.coordinator.has_subscriptions());
    }

    #[test]
    fn a_chart_on_screen_prices_its_market_alone() {
        let mut rig = Rig::new();
        rig.order(PaperOrderType::Limit, Some(50.0));
        rig.charted(60.0, rig.now_ms, rig.now_ms);
        rig.quoted(49.0, rig.now_ms + 1_000);
        rig.tick(CHARTED_MS);
        assert!(!rig.coordinator.has_subscriptions(), "the chart has it");
        assert_eq!(rig.last_status(), PaperOrderStatus::Working);

        // Its tab is hidden: it stops saying what it has.
        rig.tick(CHARTED_MS + 1);
        assert!(rig.coordinator.has_subscriptions());
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);
    }

    #[test]
    fn a_price_older_than_the_charts_last_fills_nothing_once_the_chart_is_hidden() {
        let mut rig = Rig::new();
        rig.order(PaperOrderType::Limit, Some(50.0));
        let shown = rig.now_ms + 4_000;
        rig.charted(60.0, shown, shown);
        // Given four seconds before the chart's, read three after it.
        rig.quoted(49.0, rig.now_ms);
        rig.tick(4_000 + CHARTED_MS + 1);
        assert_eq!(rig.last_status(), PaperOrderStatus::Working);
        assert_eq!(rig.mark(), Some(60.0));
        // The feed's next price is of after it.
        rig.quoted(49.0, shown + 1);
        rig.tick(4_000 + CHARTED_MS + 2);
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);
    }

    #[test]
    fn a_price_from_before_an_order_was_placed_does_not_fill_it() {
        let mut rig = Rig::new();
        let before = rig.now_ms - 1_000;
        rig.order(PaperOrderType::Limit, Some(50.0));
        rig.quoted(49.0, before);
        rig.tick(0);
        assert_eq!(rig.last_status(), PaperOrderStatus::Working);
        assert_eq!(rig.mark(), Some(49.0));
        rig.quoted(49.0, rig.now_ms);
        rig.tick(FLUSH_MS);
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);
    }

    #[test]
    fn a_chart_with_an_older_price_than_the_feeds_does_not_hold_the_feed_back() {
        let mut rig = Rig::new();
        rig.order(PaperOrderType::Limit, Some(50.0));
        rig.quoted(60.0, rig.now_ms);
        rig.tick(0);
        // The tab is shown again with the candles it was hidden with.
        rig.charted(80.0, rig.now_ms - 20_000, rig.now_ms + 1);
        rig.quoted(49.0, rig.now_ms + 1);
        rig.tick(FLUSH_MS);
        assert_eq!(rig.last_status(), PaperOrderStatus::Filled);
    }

    #[test]
    fn an_order_is_priced_as_it_is_placed_and_a_price_is_new_for_a_moment() {
        let mut rig = Rig::new();
        let key = instrument().key;
        let now = rig.now_ms;
        assert!(rig.host.lacks_new_price(&key, now));
        let placed = rig.order(PaperOrderType::Market, None);
        assert_eq!(placed, PaperOrderStatus::Rejected);

        rig.quoted(100.0, now);
        rig.host.price_now(&instrument(), &rig.book, now);
        assert!(!rig.host.lacks_new_price(&key, now + NEW_MS));
        assert!(rig.host.lacks_new_price(&key, now + NEW_MS + 1));
        let placed = rig.order(PaperOrderType::Market, None);
        assert_eq!(placed, PaperOrderStatus::Filled);
        assert_eq!(rig.host.snapshot().fills[0].price, 100.0);
    }

    #[test]
    fn a_price_from_before_the_computer_slept_is_not_taken() {
        let mut rig = Rig::new();
        rig.order(PaperOrderType::Limit, Some(50.0));
        // Still labelled live: the feed has not had its turn since.
        rig.quoted(49.0, rig.now_ms);
        rig.tick(3_600_000);
        assert_eq!(rig.last_status(), PaperOrderStatus::Working);
        assert_eq!(rig.mark(), None);
    }

    // 2024-01-15 (Monday) 15:00 UTC = 10:00 in New York.
    const TRADING: i64 = 1_705_330_800_000;

    fn aapl() -> InstrumentId {
        InstrumentId::new(DataSource::Alpaca, "AAPL")
    }

    fn quote_of(
        market: &InstrumentId,
        snapshot: &WatchlistQuote,
        now_ms: i64,
    ) -> Option<PaperQuote> {
        snapshot_quote("x".into(), market, (snapshot, now_ms), now_ms)
    }

    #[test]
    fn a_snapshot_of_an_old_tick_is_stamped_with_the_ticks_time() {
        let tick = WatchlistQuote {
            timestamp_ms: Some(1_000),
            ..snapshot(Some(50.95), Freshness::Live)
        };
        let stamp = |source| {
            quote_of(&InstrumentId::new(source, "EURUSD"), &tick, 100_000)
                .expect("quote")
                .timestamp
        };
        assert_eq!(stamp(DataSource::Biquote), 1_000);
        assert_eq!(stamp(DataSource::Tiingo), 1_000);
        // Alpaca's time is its last trade's, which says nothing against the price still standing.
        assert_eq!(stamp(DataSource::Alpaca), 100_000);
    }

    #[test]
    fn a_current_snapshot_is_stamped_with_the_time_its_provider_gave_it() {
        let live = snapshot(Some(200.0), Freshness::Live);
        let quote =
            snapshot_quote("x".into(), &aapl(), (&live, TRADING - 4_000), TRADING).expect("quote");
        assert_eq!(quote.last, Some(200.0));
        assert_eq!(quote.timestamp, TRADING - 4_000);
        assert!(quote.is_market_open);
        let closed = snapshot(Some(200.0), Freshness::MarketClosed);
        let quote = quote_of(&aapl(), &closed, TRADING).expect("quote");
        assert!(!quote.is_market_open);
    }

    #[test]
    fn a_snapshot_still_labelled_live_fills_nothing_once_the_market_stops() {
        let live = snapshot(Some(2_650.0), Freshness::Live);
        let gold = InstrumentId::new(DataSource::Yahoo, "GC=F");
        let open_at = |now| quote_of(&gold, &live, now).expect("quote").is_market_open;
        // Gold rests 17:00 to 18:00 in New York, published 10 minutes late.
        let five_pm = TRADING + 7 * 3_600_000;
        assert!(open_at(five_pm + 9 * 60_000));
        assert!(!open_at(five_pm + 11 * 60_000));
    }

    #[test]
    fn a_snapshot_that_is_stale_or_unpriced_is_withheld() {
        for quote in [
            snapshot(Some(200.0), Freshness::Stale),
            snapshot(Some(200.0), Freshness::Unavailable),
            snapshot(None, Freshness::Live),
            snapshot(Some(0.0), Freshness::Live),
            snapshot(Some(f64::NAN), Freshness::Live),
        ] {
            assert!(quote_of(&aapl(), &quote, TRADING).is_none());
        }
    }
}
