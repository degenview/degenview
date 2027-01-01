//! Bitvavo's order book: one socket with the `book` diffs and the trades, a REST snapshot of
//! 1,000 levels a side to start the book from, and the tick size from the market's listing. Each
//! change to a book raises its `nonce` by one, in the snapshot and the diffs alike, until the
//! exchange's engine restarts and counts again from the start, the socket still connected.

use super::{BASE_URL, Bitvavo, HOST, SOCKET_URL};
use crate::ports::http::{Error, Request};
use crate::url::encode_component;
use crate::venue::depth::{DepthError, DepthSource, DepthVenue, Sessions, parse_levels};
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::depth::{
    BookEvent, BookSync, Delta, Event, Levels, NonceStream, Price, Snapshot, Trade,
};
use degenview_market_core::exchange::Market;
use degenview_market_core::taker_flow::Taker;
use serde_json::{Value, json};
use std::time::Duration;

/// The most the snapshot gives.
const SNAPSHOT_LEVELS: u32 = 1_000;

/// The spot book. It asks Bitvavo through the venue's own `Http`.
struct Book<'a>(&'a Bitvavo);

impl DepthVenue for Book<'_> {
    fn sessions(&self, symbol: &str) -> Sessions {
        let subscribe = json!({
            "action": "subscribe",
            "channels": [
                {"name": "book", "markets": [symbol]},
                {"name": "trades", "markets": [symbol]},
            ],
        });
        Sessions {
            trades: None,
            book: Session {
                url: SOCKET_URL.to_owned(),
                host: HOST.to_owned(),
                port: 443,
                subscribe: vec![subscribe.to_string()],
                // A thin market can be quiet for a long while: the pong says the socket is alive.
                after: None,
                max_data_silence: Duration::from_secs(600),
                keepalive: Keepalive::Frame,
            },
        }
    }

    fn tick_size(&self, symbol: &str) -> Result<Price, DepthError> {
        let url = format!("{BASE_URL}/markets?market={}", encode_component(symbol));
        parse_tick_size(&get(self.0, &url, symbol)?)
    }

    fn book_sync(&self) -> Box<dyn BookSync> {
        Box::new(NonceStream::default())
    }

    fn snapshot(&self, symbol: &str) -> Result<Snapshot, DepthError> {
        let url = format!(
            "{BASE_URL}/{}/book?depth={SNAPSHOT_LEVELS}",
            encode_component(symbol)
        );
        parse_snapshot(&get(self.0, &url, symbol)?)
    }

    fn parse(&self, text: &str) -> Vec<Event> {
        parse_message(text).into_iter().collect()
    }
}

/// Bitvavo answers an unknown market with HTTP 400.
fn get(bitvavo: &Bitvavo, url: &str, symbol: &str) -> Result<String, DepthError> {
    bitvavo
        .http
        .get(&Request::get(url))
        .map_err(|error| match error {
            Error::Status(400) => DepthError::UnknownSymbol(symbol.to_owned()),
            other => DepthError::Http(other),
        })
}

/// `{"market":"BTC-EUR",…,"tickSize":"1.00"}`.
fn parse_tick_size(body: &str) -> Result<Price, DepthError> {
    let value: Value = serde_json::from_str(body).map_err(|_| DepthError::Parse("market info"))?;
    value
        .get("tickSize")
        .and_then(Value::as_str)
        .and_then(Price::parse)
        .filter(|tick| *tick > Price::ZERO)
        .ok_or(DepthError::Parse("tick size"))
}

/// `{"market":"BTC-EUR","nonce":472449079,"bids":[["54479","0.0842678"],…],"asks":[…]}`.
fn parse_snapshot(body: &str) -> Result<Snapshot, DepthError> {
    let value: Value = serde_json::from_str(body).map_err(|_| DepthError::Parse("depth"))?;
    let side = |key| value.get(key).and_then(parse_levels);
    Ok(Snapshot {
        id: value
            .get("nonce")
            .and_then(Value::as_u64)
            .ok_or(DepthError::Parse("depth"))?,
        levels: Levels {
            bids: side("bids").ok_or(DepthError::Parse("bids"))?,
            asks: side("asks").ok_or(DepthError::Parse("asks"))?,
        },
    })
}

/// * `"event":"book"`: `nonce`, and the changed `bids` and `asks`, a size of zero removing the
///   level;
/// * `"event":"trade"`: `price`, `amount`, `timestamp` (ms) and `side`, the taker's.
fn parse_message(text: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(text).ok()?;
    match value.get("event")?.as_str()? {
        "book" => {
            let nonce = value.get("nonce")?.as_u64()?;
            Some(Event::Book(BookEvent::Delta(Delta {
                previous: None,
                first: nonce,
                last: nonce,
                levels: Levels {
                    bids: parse_levels(value.get("bids")?)?,
                    asks: parse_levels(value.get("asks")?)?,
                },
            })))
        }
        "trade" => {
            let trade = parse_trade(&value)?;
            Some(Event::Trade(Trade {
                time_ms: trade.time_ms,
                price: Price::parse(trade.price)?,
                size: trade.size,
                taker: trade.taker,
            }))
        }
        _ => None,
    }
}

/// What a `trade` event says, for the book's tape and the taker flow alike.
pub(super) struct RawTrade<'a> {
    pub time_ms: i64,
    /// The price as the exchange wrote it, in the market's quote currency.
    pub price: &'a str,
    pub size: f64,
    pub taker: Taker,
}

/// `price`, `amount`, `timestamp` (ms) and `side`, the taker's; `None` for a row that says less,
/// or that trades nothing.
pub(super) fn parse_trade(value: &Value) -> Option<RawTrade<'_>> {
    let taker = match value.get("side")?.as_str()? {
        "buy" => Taker::Buy,
        "sell" => Taker::Sell,
        _ => return None,
    };
    let size = value.get("amount")?.as_str()?.parse::<f64>().ok()?;
    (size > 0.0).then_some(RawTrade {
        time_ms: value.get("timestamp")?.as_i64()?,
        price: value.get("price")?.as_str()?,
        size,
        taker,
    })
}

impl DepthSource for Bitvavo {
    fn book(&self, _: Market) -> Box<dyn DepthVenue + '_> {
        // It lists spot markets only.
        Box::new(Book(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::depth::{DepthRecord, SyncOutcome};

    const SNAPSHOT: &str = r#"{"market":"PEPE-EUR","nonce":10,"bids":[["0.0000032853","278947896"]],"asks":[["0.0000032866","431004324"]],"timestamp":1796089753598410663}"#;

    fn diff(nonce: u64) -> String {
        format!(
            r#"{{"event":"book","market":"PEPE-EUR","nonce":{nonce},"bids":[["0.00000327","0"]],"asks":[],"timestamp":1}}"#
        )
    }

    fn price(text: &str) -> Price {
        Price::parse(text).unwrap()
    }

    #[test]
    fn one_subscribe_names_the_book_and_the_trades_of_the_market() {
        let rig = Rig::new();
        let venue = Bitvavo::new(&rig.context());
        let session = venue.book(Market::Spot).sessions("BTC-EUR").book;
        let sent: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            sent,
            json!({"action": "subscribe", "channels": [
                {"name": "book", "markets": ["BTC-EUR"]},
                {"name": "trades", "markets": ["BTC-EUR"]},
            ]})
        );
        assert_eq!(session.url, "wss://ws.bitvavo.com/v2/");
    }

    #[test]
    fn the_snapshot_and_the_tick_size_are_asked_of_the_market() {
        let rig = Rig::new();
        rig.http.on("/PEPE-EUR/book", SNAPSHOT);
        rig.http.on(
            "/markets?market=PEPE-EUR",
            r#"{"market":"PEPE-EUR","tickSize":"0.000000000100"}"#,
        );
        let venue = Bitvavo::new(&rig.context());
        let book = venue.book(Market::Spot);
        assert_eq!(book.tick_size("PEPE-EUR"), Ok(price("0.0000000001")));
        let snapshot = book.snapshot("PEPE-EUR").unwrap();
        assert_eq!(snapshot.id, 10);
        assert_eq!(snapshot.levels.bids[0].0, price("0.0000032853"));
        assert_eq!(
            rig.http.urls(),
            [
                "https://api.bitvavo.com/v2/markets?market=PEPE-EUR",
                "https://api.bitvavo.com/v2/PEPE-EUR/book?depth=1000",
            ]
        );
    }

    #[test]
    fn a_400_is_a_market_it_does_not_list() {
        let rig = Rig::new();
        rig.http.fail("/markets", Error::Status(400));
        let venue = Bitvavo::new(&rig.context());
        assert_eq!(
            venue.book(Market::Spot).tick_size("NOPE-EUR"),
            Err(DepthError::UnknownSymbol("NOPE-EUR".to_owned()))
        );
    }

    #[test]
    fn diffs_follow_the_snapshot_nonce_by_nonce_and_a_skipped_one_asks_for_another() {
        let rig = Rig::new();
        let venue = Bitvavo::new(&rig.context());
        let book = venue.book(Market::Spot);
        let mut record = DepthRecord::new(book.book_sync());
        record.set_tick(price("0.0000000001"));
        record.link(true);
        let start = parse_snapshot(SNAPSHOT).unwrap();
        record.apply(Event::Book(BookEvent::Snapshot(start)), 0);
        let mut take = |nonce| {
            let event = book.parse(&diff(nonce)).pop().expect("a diff");
            record.apply(event, 0)
        };
        assert_eq!(take(10), SyncOutcome::Stale);
        assert_eq!(take(11), SyncOutcome::Applied);
        assert_eq!(take(12), SyncOutcome::Applied);
        assert_eq!(take(14), SyncOutcome::NeedsSnapshot);
        assert!(record.needs_snapshot());
        // The engine restarting: a number far back is not old news.
        record.apply(
            Event::Book(BookEvent::Snapshot(parse_snapshot(SNAPSHOT).unwrap())),
            0,
        );
        let mut take = |nonce| {
            let event = book.parse(&diff(nonce)).pop().expect("a diff");
            record.apply(event, 0)
        };
        assert_eq!(take(1), SyncOutcome::NeedsSnapshot);
    }

    #[test]
    fn a_trades_side_is_the_takers() {
        let text = r#"{"event":"trade","id":"x","amount":"0.00073262","price":"54462","timestamp":1796089734786,"market":"BTC-EUR","side":"sell","timestampNs":1}"#;
        let Some(Event::Trade(trade)) = parse_message(text) else {
            panic!("not a trade");
        };
        assert_eq!(
            (trade.taker, trade.price, trade.size, trade.time_ms),
            (Taker::Sell, price("54462"), 0.00073262, 1_796_089_734_786)
        );
    }

    #[test]
    fn answers_errors_and_damaged_rows_are_ignored() {
        for ignored in [
            "not json",
            r#"{"event":"subscribed","subscriptions":{"book":["BTC-EUR"]}}"#,
            r#"{"action":"subscribe","errorCode":205,"error":"market parameter is invalid."}"#,
            r#"{"event":"book","nonce":1,"bids":[["x","1"]],"asks":[]}"#,
            r#"{"event":"trade","side":"buy","amount":"0","price":"1","timestamp":1}"#,
            r#"{"event":"trade","side":"none","amount":"1","price":"1","timestamp":1}"#,
        ] {
            assert!(parse_message(ignored).is_none(), "{ignored}");
        }
    }
}
