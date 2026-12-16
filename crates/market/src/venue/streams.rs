//! A venue's sockets: the forming candle of a chart's market, and the prices of a watchlist's.

use crate::venue::socket::{Frame, Session};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::Arc;

/// Turns one message of a venue's candle stream into the `(symbol, kline)` updates it carries:
/// none for a message that is not a candle, several where a venue puts many in one.
pub type CandleParser = Arc<dyn Fn(Frame<'_>) -> Vec<(String, Kline)> + Send + Sync>;

/// What a candle feed runs: the connections to open and how to read their messages.
pub struct CandleSockets {
    pub sessions: Vec<Session>,
    /// The markets each session carries, in step with `sessions`. `None`: every session carries
    /// every market asked for. A venue that splits the markets over several connections (its cap
    /// per connection) says how, so a connection that breaks is a gap for its markets only.
    pub markets: Option<Vec<Vec<VenueSymbol>>>,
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
            markets: None,
            parse: Arc::new(move |frame| match frame {
                Frame::Text(text) => parse(text).into_iter().collect(),
                Frame::Binary(_) => Vec::new(),
            }),
        }
    }

    /// Says which markets each session carries: `markets[i]` are the markets of `sessions[i]`.
    pub fn carrying(mut self, markets: Vec<Vec<VenueSymbol>>) -> Self {
        debug_assert_eq!(markets.len(), self.sessions.len());
        self.markets = Some(markets);
        self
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

    /// The sockets of `base` candles for `symbols` of `listing`; `None` when the venue's socket
    /// cannot carry that candle length.
    fn open(
        &self,
        listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleSockets>;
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

/// Turns one text message of a venue's ticker socket into what it refuses, if it is a refusal.
pub type RefusalParser = fn(&str) -> Option<StreamRefusal>;

/// Turns one text message of a venue's ticker socket into the markets the venue says the
/// connection is subscribed to, if it is such an acknowledgement. The list is the complete set
/// the connection carries now (not what changed), in the venue's own spelling.
pub type AcknowledgementParser = fn(&str) -> Option<Vec<String>>;

/// What a venue adds to a tick its parser read, from what only the venue holds.
pub type TickFinisher = Arc<dyn Fn(&mut StreamTick) + Send + Sync>;

/// Why a ticker socket's venue turned a connection or subscription down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamRefusal {
    /// The account already has the connections its plan allows (Alpaca: error 406).
    ConnectionLimit,
    /// More symbols than the plan carries (Alpaca: 405).
    SymbolLimit,
    /// The login was not accepted or not given in time (Alpaca: 401, 402, 404).
    Login,
    /// The plan does not include this feed (Alpaca: 409).
    NotSubscribed,
    /// Any other error code of the venue.
    Other(u16),
}

/// A venue whose watchlist prices come from one shared ticker socket, REST filling in.
pub trait QuoteStream: Send + Sync {
    /// Whether the socket prices `market`'s markets; the others are polled.
    fn carries(&self, market: Market) -> bool {
        market == Market::Spot
    }

    /// The ticker of `products` and how to read it.
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser);

    /// Whether the socket can be opened at all (its venue has the keys it needs). A source that
    /// cannot is polled like any other.
    fn available(&self) -> bool {
        true
    }

    /// A number that changes whenever what the socket signs in with does (a key saved, replaced or
    /// removed), and is the same otherwise: the app opens the socket again, and asks `available`
    /// again, when it changes. Read every tick of the quote loop, so it must be an atomic read,
    /// never a Keychain lookup. A socket that needs no login keeps the default.
    fn login_stamp(&self) -> u64 {
        0
    }

    /// Whether the socket carries only the markets some reader names (a watchlist's selected
    /// row, an open chart), not every visible market of the source. Alpaca's free plan allows one
    /// connection and a small symbol allowance, so the app opens one for the union of what is
    /// asked (`service::live::trades`), and everything else is polled.
    fn named_only(&self) -> bool {
        false
    }

    /// The most markets one connection of this socket may carry, where the plan caps it
    /// (`named_only` sockets): the app keeps the union within it, most wanted first.
    fn symbol_allowance(&self) -> Option<usize> {
        None
    }

    /// How to read a text message of the socket that refuses: the connection or the symbols were
    /// not accepted. The tick parser skips such a message, so it is read here.
    fn refusals(&self) -> Option<RefusalParser> {
        None
    }

    /// How to read a text message of the socket that says which markets it is now subscribed to
    /// (`named_only` sockets). A connection that was sent a subscription is not yet one that was
    /// given it: the venue may refuse it, or the connection itself, and only this message says
    /// what really is carried. `None` (the default): the venue says nothing, and a connection that
    /// is up is taken to carry what it was asked for.
    fn acknowledgements(&self) -> Option<AcknowledgementParser> {
        None
    }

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
