//! The exchanges' public trade streams for one asset, added up into one [`Flow`] while somebody is
//! looking: the `{ASSET}USDT` spot and perpetual markets of Binance and Bybit, and Bitvavo's
//! `{ASSET}-EUR`, leaving out a market whose ticker names something else. One thread per market (`service::stream`), on the lease the viewer renews each
//! frame it draws. The flow is in dollars: a euro market's trades are converted as they come in,
//! at the day's reference rate.

use crate::clock::now_ms;
use crate::model::portfolio::PortfolioCurrency;
use crate::service::fx::FxRateService;
use crate::service::notify::Notify;
pub use crate::service::stream::Lease;
use crate::service::stream::{Stream, Worker};
use crate::service::{for_exchange, for_source};
use degenview_market::venue::flows::{Heard, TradeParser};
use degenview_market::venue::socket::Session;
use degenview_market_core::exchange::{Exchange, ExchangeMarket, FlowCurrency, Market};
use degenview_market_core::lock::lock;
use degenview_market_core::market::grammar::perpetual::join_market;
use degenview_market_core::taker_flow::{Flow, FlowAsset, Trade};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a euro socket waits before asking again for a rate it could not get.
const RETRY_AFTER: Duration = Duration::from_secs(10);
/// How often a running feed asks for the rate again; it changes once a day.
const RATE_FRESH: Duration = Duration::from_secs(3600);

/// What a euro is worth in dollars, when it can be had. May block on the network.
pub type EuroRate = Arc<dyn Fn() -> Option<f64> + Send + Sync>;

/// The app's rate: the one portfolios and alerts convert by.
pub fn euro_rate(fx: Arc<FxRateService>) -> EuroRate {
    Arc::new(move || fx.rate(PortfolioCurrency::Eur, PortfolioCurrency::Usd))
}

/// Whether `exchange` lists `ticker`'s perpetual as something other than a coin; `None` when its
/// list cannot be had now. May block on the network.
pub fn lists_traditional(exchange: Exchange, ticker: &str) -> Option<bool> {
    let Some(listings) = for_source(exchange.source()).traditional() else {
        return Some(false);
    };
    let perpetual = join_market(&format!("{ticker}USDT"), Market::Perpetual);
    let listing = listings.traditional_listing(&perpetual);
    listing.ok().map(|listing| listing.is_some())
}

/// What a socket's trades are multiplied by to be dollars.
struct Dollars {
    /// Where a euro market's rate is asked again; none for a dollar market.
    euro: Option<EuroRate>,
    rate: f64,
    asked: Instant,
}

impl Dollars {
    /// For the trades of `venue`. A euro market has none until the rate can be had, so `None`
    /// means to try again: unconverted euros must never be added up as dollars.
    fn of(venue: ExchangeMarket, euro: &EuroRate) -> Option<Self> {
        let (euro, rate) = match venue.flow_currency() {
            FlowCurrency::Dollar => (None, 1.0),
            FlowCurrency::Euro => (Some(Arc::clone(euro)), usable(euro())?),
        };
        Some(Self {
            euro,
            rate,
            asked: Instant::now(),
        })
    }

    /// The rate now, asked again once it is old; the last one stands when it cannot be had.
    fn rate(&mut self) -> f64 {
        if let Some(euro) = &self.euro
            && self.asked.elapsed() >= RATE_FRESH
        {
            self.rate = usable(euro()).unwrap_or(self.rate);
            self.asked = Instant::now();
        }
        self.rate
    }
}

fn usable(rate: Option<f64>) -> Option<f64> {
    rate.filter(|rate| rate.is_finite() && *rate > 0.0)
}

/// The running sockets of one asset; dropping it closes them.
pub struct TakerFlowFeed {
    stream: Stream,
}

impl TakerFlowFeed {
    /// Starts every venue's trade stream for `asset`, adding what it trades, in dollars, to
    /// `flow`. A euro market's socket opens once `euro` gives a rate, and a perpetual's once the
    /// exchange's list says what its ticker names; until then it counts as not connected. A market
    /// whose ticker names something else is noted as not listing the asset.
    pub fn start(
        asset: &FlowAsset,
        flow: Arc<Mutex<Flow>>,
        euro: EuroRate,
        lease: Lease,
        repaint: Notify,
    ) -> Self {
        let stream = Stream::new(lease, repaint);
        for venue in ExchangeMarket::TAKER_FLOW {
            let Some(trades) = for_exchange(venue.exchange).taker_flow() else {
                continue;
            };
            let flow = Arc::clone(&flow);
            let asset = asset.clone();
            let euro = Arc::clone(&euro);
            stream.spawn(move |worker| {
                let listed = asset.listed_on(venue);
                let traditional = match venue.market {
                    Market::Spot => Some(false),
                    Market::Perpetual => {
                        worker.retry(RETRY_AFTER, || lists_traditional(venue.exchange, listed))
                    }
                };
                let Some(traditional) = traditional else {
                    return;
                };
                if !asset.is_on(venue, traditional) {
                    lock(&flow).unlisted(venue);
                    worker.wake();
                    // Parked until shutdown: a thread that ended would count the feed as broken.
                    worker.retry(RETRY_AFTER, || None::<()>);
                    return;
                }
                let Some(mut dollars) = worker.retry(RETRY_AFTER, || Dollars::of(venue, &euro))
                else {
                    return;
                };
                let (session, parse) = trades.open(venue.market, listed);
                let socket = Socket {
                    venue,
                    parse,
                    confirms: trades.confirms(),
                };
                follow(worker, &flow, &session, &socket, &mut dollars);
            });
        }
        Self { stream }
    }

    /// Whether every stream still runs; see [`Stream::is_running`].
    pub fn is_running(&self) -> bool {
        self.stream.is_running()
    }
}

/// One venue's trade socket: how it is read.
struct Socket {
    venue: ExchangeMarket,
    parse: TradeParser,
    /// Whether it answers the subscription (`TakerFlowStream::confirms`).
    confirms: bool,
}

fn follow(
    worker: &Worker,
    flow: &Mutex<Flow>,
    session: &Session,
    socket: &Socket,
    dollars: &mut Dollars,
) {
    worker.run_linked(
        session,
        |up| {
            // A socket that answers is not yet followed when it connects.
            if !up || !socket.confirms {
                lock(flow).link(socket.venue, up, now_ms());
                worker.wake();
            }
        },
        |text| {
            let heard = (socket.parse)(socket.venue, text);
            if take(flow, socket.venue, heard, dollars.rate()) {
                worker.wake();
            }
            true
        },
    );
}

/// Puts what a message of `venue`'s socket says on the flow; whether that changed anything.
fn take(flow: &Mutex<Flow>, venue: ExchangeMarket, heard: Heard, rate: f64) -> bool {
    match heard {
        Heard::Trades(trades) => add(flow, trades, rate),
        Heard::Subscribed => {
            lock(flow).link(venue, true, now_ms());
            true
        }
        Heard::Unlisted => {
            lock(flow).unlisted(venue);
            true
        }
    }
}

/// Puts a message's trades on the flow, each worth `rate` times what its market says; whether
/// there were any.
fn add(flow: &Mutex<Flow>, trades: Vec<Trade>, rate: f64) -> bool {
    if trades.is_empty() {
        return false;
    }
    let now = now_ms();
    let mut flow = lock(flow);
    for mut trade in trades {
        trade.notional *= rate;
        flow.push(trade, now);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::labels;
    use degenview_market_core::DataSource;
    use degenview_market_core::taker_flow::Taker;
    use std::time::Duration;

    #[test]
    fn a_message_with_trades_fills_the_flow_and_one_without_changes_nothing() {
        let flow = Mutex::new(Flow::default());
        assert!(!add(&flow, Vec::new(), 1.0));
        assert_eq!(lock(&flow).revision(), 0);
        let trade = Trade {
            venue: ExchangeMarket::TAKER_FLOW[0],
            notional: 250.0,
            taker: Taker::Buy,
            time_ms: now_ms(),
        };
        assert!(add(&flow, vec![trade, trade], 1.0));
        assert_eq!(lock(&flow).snapshot(now_ms()).all.minute.buy, 500.0);
        // Converted as they are taken in.
        assert!(add(&flow, vec![trade], 1.2));
        assert_eq!(lock(&flow).snapshot(now_ms()).all.minute.buy, 800.0);
    }

    #[test]
    fn a_market_is_followed_once_its_subscription_is_taken() {
        let flow = Mutex::new(Flow::default());
        let venue = venue_in(FlowCurrency::Euro);
        let observed = |flow: &Mutex<Flow>| {
            let snapshot = lock(flow).snapshot(now_ms() + 60_000);
            let spans = snapshot.venues.iter().find(|(at, _)| *at == venue);
            spans.expect("listed in the flow").1.observed.minute
        };
        assert!(!take(&flow, venue, Heard::Trades(Vec::new()), 1.0));
        assert_eq!(observed(&flow), 0);
        assert!(take(&flow, venue, Heard::Subscribed, 1.0));
        assert!(observed(&flow) > 0);
        assert!(take(&flow, venue, Heard::Unlisted, 1.0));
        assert_eq!(lock(&flow).snapshot(now_ms()).unlisted, [venue]);
    }

    fn venue_in(currency: FlowCurrency) -> ExchangeMarket {
        *ExchangeMarket::TAKER_FLOW
            .iter()
            .find(|venue| venue.flow_currency() == currency)
            .expect("a venue")
    }

    #[test]
    fn a_euro_market_waits_for_a_rate_and_a_dollar_market_never_asks_for_one() {
        let none: EuroRate = Arc::new(|| None);
        assert!(Dollars::of(venue_in(FlowCurrency::Euro), &none).is_none());
        let dollar = Dollars::of(venue_in(FlowCurrency::Dollar), &none);
        assert_eq!(dollar.expect("no rate needed").rate(), 1.0);
        for broken in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let rate: EuroRate = Arc::new(move || Some(broken));
            assert!(Dollars::of(venue_in(FlowCurrency::Euro), &rate).is_none());
        }
    }

    #[test]
    fn the_euro_rate_is_asked_again_once_old_and_kept_when_it_cannot_be_had() {
        let answers = Arc::new(Mutex::new(vec![Some(1.3), None, Some(1.2)]));
        let rate: EuroRate = Arc::new(move || lock(&answers).pop().flatten());
        let mut dollars = Dollars::of(venue_in(FlowCurrency::Euro), &rate).expect("a rate");
        assert_eq!(dollars.rate(), 1.2, "still fresh");
        let old = || Instant::now().checked_sub(RATE_FRESH).expect("an hour ago");
        dollars.asked = old();
        assert_eq!(dollars.rate(), 1.2, "no answer: the last stands");
        dollars.asked = old();
        assert_eq!(dollars.rate(), 1.3);
    }

    /// Asks every venue for an asset some of them do not list, and prints which said so. Run with
    /// `cargo test --lib taker_flow::tests::live_venues_say -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_venues_say_what_they_do_not_list() {
        let flow = Arc::new(Mutex::new(Flow::default()));
        let lease = Lease::default();
        lease.renew(Duration::from_secs(60));
        let euro: EuroRate = Arc::new(|| Some(1.1));
        let asset = FlowAsset::of_chart(DataSource::Binance, "NOPEXXUSDT", false).expect("crypto");
        let feed = TakerFlowFeed::start(&asset, Arc::clone(&flow), euro, lease, Notify::new(|| {}));
        std::thread::sleep(Duration::from_secs(8));
        let unlisted: Vec<String> = lock(&flow)
            .snapshot(now_ms())
            .unlisted
            .into_iter()
            .map(labels::exchange_market)
            .collect();
        println!("not listed on {unlisted:?}");
        assert!(feed.is_running());
        // Binance's stream answers nothing, so it cannot say.
        assert_eq!(unlisted, ["Bybit spot", "Bybit perp", "Bitvavo spot"]);
    }

    /// Asks the real lists what tickers that stocks and coins share name. Run with
    /// `cargo test --lib taker_flow::tests::live_lists -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_lists_say_which_perpetuals_are_not_coins() {
        for (exchange, ticker, traditional) in [
            (Exchange::Binance, "CAT", true),
            (Exchange::Binance, "BTC", false),
            (Exchange::Binance, "1000CAT", false),
            (Exchange::Binance, "ON", false),
            (Exchange::Bybit, "ON", true),
            (Exchange::Bybit, "BTC", false),
            (Exchange::Bybit, "1000CAT", false),
        ] {
            assert_eq!(
                lists_traditional(exchange, ticker),
                Some(traditional),
                "{exchange:?} {ticker}"
            );
        }
    }

    /// Listens to the real sockets for BTC until every venue has traded, and prints one trade of
    /// each. Run with
    /// `cargo test --lib taker_flow::tests::live_venues -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_venues_trade_btc() {
        let flow = Arc::new(Mutex::new(Flow::default()));
        let lease = Lease::default();
        lease.renew(Duration::from_secs(120));
        let fx = Arc::new(FxRateService::live(None));
        let euro = euro_rate(fx);
        println!("a euro is {:?} dollars", euro());
        let asset = FlowAsset::of_chart(DataSource::Binance, "BTCUSDT", false).expect("crypto");
        let feed = TakerFlowFeed::start(&asset, Arc::clone(&flow), euro, lease, Notify::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut heard = [false; ExchangeMarket::TAKER_FLOW.len()];
        while std::time::Instant::now() < deadline && heard.iter().any(|seen| !seen) {
            std::thread::sleep(Duration::from_secs(1));
            let snapshot = lock(&flow).snapshot(now_ms());
            for (index, (venue, spans)) in snapshot.venues.iter().enumerate() {
                if !heard[index] && spans.hour.total() > 0.0 {
                    heard[index] = true;
                    println!(
                        "{}: bought {:.0}, sold {:.0}",
                        labels::exchange_market(*venue),
                        spans.hour.buy,
                        spans.hour.sell
                    );
                }
            }
        }
        assert!(feed.is_running());
        assert!(heard.iter().all(|seen| *seen), "heard from {heard:?}");
        let observed = lock(&flow).snapshot(now_ms()).all.observed;
        assert!(observed.minute > 0, "every socket reported being connected");
    }
}
