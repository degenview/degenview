//! A venue's sockets: the forming candle of a chart's market, and the prices of a watchlist's.

use crate::venue::socket::{Frame, Session};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Turns one message of a venue's candle stream into the `(symbol, kline)` updates it carries:
/// none for a message that is not a candle, several where a venue puts many in one.
pub type CandleParser = Arc<dyn Fn(Frame<'_>) -> Vec<(String, Kline)> + Send + Sync>;

/// What a candle feed runs: the connections to open and how to read their messages.
pub struct CandleSockets {
    pub sessions: Vec<Session>,
    pub parse: CandleParser,
}

impl CandleSockets {
    /// Sockets whose messages are all text.
    pub fn text(
        sessions: Vec<Session>,
        parse: impl Fn(&str) -> Option<(String, Kline)> + Send + Sync + 'static,
    ) -> Self {
        Self {
            sessions,
            parse: Arc::new(move |frame| match frame {
                Frame::Text(text) => parse(text).into_iter().collect(),
                Frame::Binary(_) => Vec::new(),
            }),
        }
    }
}

/// Takes a price into what a feed of prices has seen of its market's bar, the one that opens and
/// closes at `bar`: the kline as it stands, which a [`CandleStream::partial`] feed sends, or
/// `None` for a price of an earlier bar than the one held.
pub(crate) fn see_price(
    seen: &mut HashMap<String, Kline>,
    symbol: String,
    (open_time, close_time): (i64, i64),
    price: f64,
) -> Option<(String, Kline)> {
    let bar = match seen.get(&symbol) {
        Some(bar) if bar.open_time > open_time => return None,
        Some(bar) if bar.open_time == open_time => Kline {
            high: bar.high.max(price),
            low: bar.low.min(price),
            close: price,
            ..bar.clone()
        },
        _ => Kline {
            open_time,
            close_time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        },
    };
    seen.insert(symbol.clone(), bar.clone());
    Some((symbol, bar))
}

/// Candles a venue delivers from a thread of its own, where there is more to a stream than
/// subscribing and listening (cTrader's authenticated connection). It blocks until `shutdown` is
/// set and does all of its I/O in there, so opening one never waits.
pub type CandleTask = Box<dyn FnOnce(&AtomicBool, &mut dyn FnMut(String, Kline)) + Send>;

/// How a venue's candle stream is run.
pub enum CandleFeed {
    /// Sockets the app connects, reconnects and reads.
    Sockets(CandleSockets),
    /// The venue's own thread.
    Task(CandleTask),
}

impl CandleFeed {
    pub fn sockets(self) -> Option<CandleSockets> {
        match self {
            Self::Sockets(sockets) => Some(sockets),
            Self::Task(_) => None,
        }
    }
}

/// A venue whose chart takes its forming candle from a socket instead of waiting for the next
/// refresh.
pub trait CandleStream: Send + Sync {
    /// The listings whose candles the socket follows.
    fn listings(&self) -> &'static [Listing];

    /// Whether the klines hold only what the socket saw of a bar (a feed of prices): they
    /// extend the candle held (`market::live::extend_live`) instead of replacing it.
    fn partial(&self) -> bool {
        false
    }

    /// The stream of `base` candles for `symbols` of `listing`; `None` when the venue's socket
    /// cannot carry that candle length. Asked on the UI thread: it opens nothing and waits for
    /// nothing.
    fn open(
        &self,
        listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleFeed>;
}

/// One update from a ticker socket: the market as the venue names it, and its price.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamTick {
    pub source: DataSource,
    pub product_id: String,
    pub quote: SourceQuote,
}

/// Turns one text message of a venue's ticker socket into the ticks it carries: none for a
/// message that is not a price, several where a venue puts many markets in one.
pub type TickParser = fn(&str) -> Vec<StreamTick>;

/// What a venue adds to a tick its parser read, from what only the venue holds.
pub type TickFinisher = Arc<dyn Fn(&mut StreamTick) + Send + Sync>;

/// Watchlist prices a venue delivers from a thread of its own, as a [`CandleTask`] does candles.
pub trait QuoteTask: Send + Sync {
    /// Blocks until `shutdown` is set or `emit` answers `false`.
    fn run(&self, shutdown: &AtomicBool, emit: &mut dyn FnMut(StreamTick) -> bool);

    /// Follows `products` from now on. Returns at once.
    fn retarget(&self, products: &[VenueSymbol]);
}

/// How a venue's ticker is run.
pub enum QuoteFeed {
    /// A socket the app runs, and how to read it.
    Socket(Session, TickParser),
    /// The venue's own thread.
    Task(Arc<dyn QuoteTask>),
}

impl QuoteFeed {
    pub fn socket(self) -> Option<(Session, TickParser)> {
        match self {
            Self::Socket(session, parse) => Some((session, parse)),
            Self::Task(_) => None,
        }
    }
}

/// A venue whose watchlist prices come from one shared ticker, REST filling in.
pub trait QuoteStream: Send + Sync {
    /// Whether the socket prices `market`'s markets; the others are polled.
    fn carries(&self, market: Market) -> bool {
        market == Market::Spot
    }

    /// The ticker of `products`. Opens nothing and waits for nothing.
    fn open(&self, products: &[VenueSymbol]) -> QuoteFeed;

    /// The messages that make an open socket carrying `from` carry `to`, for a venue whose
    /// subscriptions change on a connection. `None` (the default) opens a new one.
    fn change(&self, _from: &[VenueSymbol], _to: &[VenueSymbol]) -> Option<Vec<String>> {
        None
    }

    /// For a venue whose tick is more than its message says (Tiingo keeps each quote and adds the
    /// price a day ago from its archive).
    fn finisher(&self) -> Option<TickFinisher> {
        None
    }
}
