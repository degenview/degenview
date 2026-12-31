//! Alpaca's stock ticker socket: trades of the real-time feed of the account's plan,
//! `wss://stream.data.alpaca.markets/v2/sip` (every US venue) on the paid one and `v2/iex` on the
//! free one. One connection and one signed subscription; the free plan carries 30 symbols, so the
//! app subscribes the union of what its readers name (see [`QuoteStream::named_only`]).
//!
//! Authentication is a message sent on the open connection, not a header (`Session::subscribe`),
//! so the same messages go out again after every reconnect. The stock feed is JSON whatever the
//! content type, unlike the option stream, so its messages are text.

use super::Alpaca;
use crate::ports::credentials::AlpacaAuth;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{
    AcknowledgementParser, QuoteStream, RefusalParser, StreamRefusal, StreamTick, TickParser,
};
use crate::venue::ticker::number;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::feed::{AlpacaFeed, AlpacaPlan};
use degenview_market_core::market::option;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

const STREAM_URL: &str = "wss://stream.data.alpaca.markets/v2";
const STREAM_HOST: &str = "stream.data.alpaca.markets";

/// How long a socket that sends no data is believed before it is reopened. Silence is not a dead
/// connection here: a thin stock goes minutes without a trade and a shut market sends nothing for
/// hours, and a reopened socket authenticates and subscribes again for nothing. A connection that
/// has really gone is the ping's to find (`Keepalive::Frame`); the poll beside the stream keeps
/// the row priced meanwhile.
const MAX_SILENCE: Duration = Duration::from_secs(24 * 60 * 60);

/// How many symbols one connection carries on the free plan (the market data docs: 30 symbols on
/// the Basic plan's websocket).
const SYMBOL_ALLOWANCE: usize = 30;

/// The symbols its trades are followed for: option contracts are another stream, and none of
/// this app's stock feed carries them.
fn shares(products: &[VenueSymbol]) -> Vec<&str> {
    products
        .iter()
        .filter(|product| option::parse(product.as_str()).is_none())
        .map(VenueSymbol::as_str)
        .collect()
}

/// The auth message the socket takes: the keys, or the sign-in's access token under the literal
/// `oauth` key, which is the one form Alpaca's socket reads an OAuth token in.
/// [`QuoteStream::available`] refuses a connection before the app opens one, so an empty pair
/// only keeps this total.
fn auth_message(auth: Option<&AlpacaAuth>) -> String {
    match auth {
        Some(AlpacaAuth::Keys { key_id, secret }) => {
            json!({"action": "auth", "key": key_id, "secret": secret})
        }
        Some(AlpacaAuth::Token { bearer }) => json!({
            "action": "auth",
            "key": "oauth",
            "secret": bearer.strip_prefix("Bearer ").unwrap_or(bearer),
        }),
        None => json!({"action": "auth", "key": "", "secret": ""}),
    }
    .to_string()
}

fn session(products: &[VenueSymbol], auth: Option<&AlpacaAuth>, plan: AlpacaPlan) -> Session {
    let feed = if plan.is_paid() {
        AlpacaFeed::Sip
    } else {
        AlpacaFeed::Iex
    };
    Session {
        url: format!("{STREAM_URL}/{}", feed.query()),
        host: STREAM_HOST.to_owned(),
        port: 443,
        subscribe: vec![
            auth_message(auth),
            json!({"action": "subscribe", "trades": shares(products)}).to_string(),
        ],
        message_gap: None,
        after: None,
        max_data_silence: MAX_SILENCE,
        keepalive: Keepalive::Frame,
    }
}

/// One message is an array of records: trades (`t`), and control messages (`success`,
/// `subscription`, `error`) that carry no price.
fn parse_ticks(text: &str) -> Vec<StreamTick> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(tick)
        .collect()
}

/// The errors a message of the stock stream carries (`{"T":"error","code":406,"msg":…}`), read
/// as what they refuse. The codes are the market data docs' list for the websocket.
fn refusals(text: &str) -> Option<StreamRefusal> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    value.as_array()?.iter().find_map(|message| {
        if message.get("T")?.as_str()? != "error" {
            return None;
        }
        let code = u16::try_from(message.get("code")?.as_u64()?).ok()?;
        Some(match code {
            406 => StreamRefusal::ConnectionLimit,
            405 => StreamRefusal::SymbolLimit,
            // The login itself: auth failed (402) or never came in time (404).
            402 | 404 => StreamRefusal::Login,
            // "not authenticated": the answer to a subscription sent while no login stands. The
            // socket sends it right behind its auth message, so it follows whatever refused that
            // (a 406 above all, which Alpaca answers to the next message too: measured
            // 2026-12-15). It says nothing the refusal before it did not.
            401 => return None,
            409 => StreamRefusal::NotSubscribed,
            other => StreamRefusal::Other(other),
        })
    })
}

/// The subscription message (`{"T":"subscription","trades":["AAPL"],…}`) Alpaca sends after every
/// subscribe and unsubscribe: the trade symbols the connection carries now, all of them. A
/// subscription it refused (error 405) is not in the list.
fn acknowledgements(text: &str) -> Option<Vec<String>> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    value.as_array()?.iter().find_map(|message| {
        if message.get("T")?.as_str()? != "subscription" {
            return None;
        }
        Some(
            message
                .get("trades")?
                .as_array()?
                .iter()
                .filter_map(|symbol| symbol.as_str().map(str::to_owned))
                .collect(),
        )
    })
}

/// Whether a trade with these conditions on this tape can be the last price. Alpaca's own bars
/// leave out every trade with one of these conditions (the market data FAQ, "How are bars
/// aggregated?": the minute bar's open, high, low and close), and the strictest condition of a
/// trade decides. B, G and W count only on the tapes the table names; a trade with one of them
/// and no tape cannot be told, and is left out.
fn sets_the_price(conditions: &[&str], tape: Option<&str>) -> bool {
    conditions.iter().all(|condition| match *condition {
        "C" | "H" | "I" | "M" | "N" | "P" | "Q" | "R" | "U" | "V" | "Z" | "4" | "7" | "9" => false,
        "B" => !matches!(tape, Some("A" | "B") | None),
        "G" => !matches!(tape, Some("C") | None),
        "W" => !matches!(tape, Some("C" | "O") | None),
        _ => true,
    })
}

fn tick(message: &Value) -> Option<StreamTick> {
    if message.get("T")?.as_str()? != "t" {
        return None;
    }
    let conditions: Vec<&str> = message
        .get("c")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !sets_the_price(&conditions, message.get("z").and_then(Value::as_str)) {
        return None;
    }
    let symbol = message.get("S")?.as_str()?;
    let price = number(message.get("p")).filter(|price| *price > 0.0)?;
    let at = message.get("t")?.as_str().and_then(parse_iso8601)?;
    Some(StreamTick {
        source: DataSource::Alpaca,
        product_id: symbol.to_owned(),
        quote: SourceQuote {
            price,
            timestamp_ms: Some(at),
            ..SourceQuote::default()
        },
    })
}

impl QuoteStream for Alpaca {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        // `available` refuses this before the app opens it; the empty auth only keeps the
        // signature total for a caller that ignores it.
        let auth = self.credentials.alpaca();
        let plan = self.known_plan();
        (session(products, auth.as_ref(), plan), parse_ticks)
    }

    fn available(&self) -> bool {
        self.credentials.alpaca_configured()
    }

    /// A plan found to be another one is a new connection too: it is another address.
    fn login_stamp(&self) -> u64 {
        self.credentials
            .alpaca_login_stamp()
            .wrapping_mul(2)
            .wrapping_add(u64::from(self.known_plan().is_paid()))
    }

    fn named_only(&self) -> bool {
        true
    }

    fn symbol_allowance(&self) -> Option<usize> {
        // The paid plan's socket has no limit of symbols.
        (!self.known_plan().is_paid()).then_some(SYMBOL_ALLOWANCE)
    }

    fn refusals(&self) -> Option<RefusalParser> {
        Some(refusals)
    }

    fn acknowledgements(&self) -> Option<AcknowledgementParser> {
        Some(acknowledgements)
    }

    fn change(&self, from: &[VenueSymbol], to: &[VenueSymbol]) -> Option<Vec<String>> {
        let (from, to) = (shares(from), shares(to));
        let added: Vec<&str> = to
            .iter()
            .copied()
            .filter(|symbol| !from.contains(symbol))
            .collect();
        let removed: Vec<&str> = from
            .iter()
            .copied()
            .filter(|symbol| !to.contains(symbol))
            .collect();
        let mut messages = Vec::new();
        if !removed.is_empty() {
            messages.push(json!({"action": "unsubscribe", "trades": removed}).to_string());
        }
        if !added.is_empty() {
            messages.push(json!({"action": "subscribe", "trades": added}).to_string());
        }
        Some(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{symbol, venue};
    use super::*;
    use crate::ports::fakes::Rig;

    fn aapl() -> VenueSymbol {
        symbol("AAPL")
    }

    fn contract() -> VenueSymbol {
        symbol("AAPL261218C00200000")
    }

    #[test]
    fn a_connection_authenticates_then_subscribes_to_the_shares_it_is_given() {
        let rig = Rig::new();
        let alpaca = venue(&rig);
        let (session, _) = alpaca.open(&[aapl(), contract()]);
        assert_eq!(session.url, "wss://stream.data.alpaca.markets/v2/iex");
        assert_eq!(session.host, "stream.data.alpaca.markets");
        assert_eq!(session.port, 443);
        assert_eq!(session.max_data_silence, MAX_SILENCE);

        let auth: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            auth,
            json!({"action": "auth", "key": "key-id", "secret": "secret"})
        );
        let subscribe: Value = serde_json::from_str(&session.subscribe[1]).unwrap();
        assert_eq!(subscribe["action"], "subscribe");
        assert_eq!(
            subscribe["trades"],
            json!(["AAPL"]),
            "an option is another stream"
        );
    }

    #[test]
    fn a_trade_is_a_tick_and_control_messages_are_not() {
        let ticks = parse_ticks(
            r#"[{"T":"success","msg":"authenticated"},
                {"T":"subscription","trades":["AAPL"]},
                {"T":"t","S":"AAPL","i":1,"x":"D","p":190.5,"s":2,
                 "t":"2024-01-16T15:00:00.123456789Z","c":["@"],"z":"C"},
                {"T":"t","S":"TSLA","p":0,"t":"2024-01-16T15:00:00Z"}]"#,
        );
        assert_eq!(ticks.len(), 1);
        let tick = &ticks[0];
        assert_eq!(tick.source, DataSource::Alpaca);
        assert_eq!(tick.product_id, "AAPL");
        assert_eq!(tick.quote.price, 190.5);
        assert_eq!(
            tick.quote.timestamp_ms,
            parse_iso8601("2024-01-16T15:00:00.123456789Z")
        );
        assert_eq!(tick.quote.previous_day_price, None);
    }

    #[test]
    fn a_trade_that_sets_no_price_in_alpacas_bars_is_no_last_price() {
        let trade = |conditions: &str, tape: &str| {
            parse_ticks(&format!(
                r#"[{{"T":"t","S":"AAPL","p":190.5,"t":"2024-01-16T15:00:00Z","c":{conditions},"z":"{tape}"}}]"#
            ))
            .len()
        };
        assert_eq!(trade(r#"["@"]"#, "C"), 1, "a regular trade");
        assert_eq!(
            trade(r#"["@","T"]"#, "C"),
            1,
            "extended hours still set the price"
        );
        assert_eq!(trade("[]", "C"), 1, "no condition");
        for excluded in ["I", "Z", "4", "7", "9", "V", "H"] {
            assert_eq!(
                trade(&format!(r#"["@","{excluded}"]"#), "C"),
                0,
                "{excluded}"
            );
        }
        // Three of them depend on the tape.
        assert_eq!(trade(r#"["B"]"#, "A"), 0);
        assert_eq!(trade(r#"["B"]"#, "C"), 1);
        assert_eq!(trade(r#"["G"]"#, "C"), 0);
        assert_eq!(trade(r#"["G"]"#, "A"), 1);
        assert_eq!(trade(r#"["W"]"#, "C"), 0);
        assert_eq!(trade(r#"["W"]"#, "B"), 1);
        // Without a tape those cannot be told.
        let bare =
            parse_ticks(r#"[{"T":"t","S":"AAPL","p":190.5,"t":"2024-01-16T15:00:00Z","c":["B"]}]"#);
        assert!(bare.is_empty());
    }

    #[test]
    fn a_quiet_thin_stock_is_no_tick_and_neither_is_unreadable_text() {
        for text in [
            r#"[{"T":"success","msg":"connected"}]"#,
            r#"[{"T":"error","code":406,"msg":"connection limit exceeded"}]"#,
            r#"not json"#,
            "",
        ] {
            assert!(parse_ticks(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn the_subscription_message_is_the_complete_set_the_connection_carries() {
        let alpaca = venue(&Rig::new());
        let read = alpaca
            .acknowledgements()
            .expect("a venue that says what it carries");
        assert_eq!(
            read(r#"[{"T":"subscription","trades":["AAPL","SPY"],"quotes":[],"bars":[]}]"#),
            Some(vec!["AAPL".to_owned(), "SPY".to_owned()])
        );
        assert_eq!(
            read(r#"[{"T":"subscription","trades":[],"quotes":[]}]"#),
            Some(Vec::new()),
            "an empty set is an answer too"
        );
        for text in [
            r#"[{"T":"success","msg":"authenticated"}]"#,
            r#"[{"T":"error","code":405,"msg":"symbol limit exceeded"}]"#,
            r#"[{"T":"t","S":"AAPL","p":1.0}]"#,
            "not json",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn the_errors_of_the_stream_are_typed_refusals_beside_the_trades_they_ride_with() {
        let alpaca = venue(&Rig::new());
        let read = alpaca.refusals().expect("a venue that reads its errors");
        let refused = |text: &str| read(text);
        assert_eq!(
            refused(r#"[{"T":"error","code":406,"msg":"connection limit exceeded"}]"#),
            Some(StreamRefusal::ConnectionLimit)
        );
        assert_eq!(
            refused(r#"[{"T":"error","code":405,"msg":"symbol limit exceeded"}]"#),
            Some(StreamRefusal::SymbolLimit)
        );
        assert_eq!(
            refused(r#"[{"T":"error","code":402,"msg":"auth failed"}]"#),
            Some(StreamRefusal::Login)
        );
        assert_eq!(
            refused(r#"[{"T":"error","code":404,"msg":"auth timeout"}]"#),
            Some(StreamRefusal::Login)
        );
        assert_eq!(
            refused(r#"[{"T":"error","code":401,"msg":"not authenticated"}]"#),
            None,
            "the follow-on of a refused login is not a refusal of its own"
        );
        assert_eq!(
            refused(r#"[{"T":"error","code":500,"msg":"internal error"}]"#),
            Some(StreamRefusal::Other(500))
        );
        assert_eq!(refused(r#"[{"T":"success","msg":"authenticated"}]"#), None);
        assert_eq!(refused("not json"), None);
        assert_eq!(alpaca.symbol_allowance(), Some(30));
    }

    #[test]
    fn changing_the_focused_stock_subscribes_and_unsubscribes_in_place() {
        let alpaca = venue(&Rig::new());
        let messages = alpaca
            .change(&[aapl(), symbol("MSFT")], &[symbol("MSFT"), symbol("TSLA")])
            .expect("in place");
        assert_eq!(messages.len(), 2);
        let removed: Value = serde_json::from_str(&messages[0]).unwrap();
        assert_eq!(
            removed,
            json!({"action": "unsubscribe", "trades": ["AAPL"]})
        );
        let added: Value = serde_json::from_str(&messages[1]).unwrap();
        assert_eq!(added, json!({"action": "subscribe", "trades": ["TSLA"]}));
        // An option contract the watchlist focused is not subscribed to the stock feed.
        let messages = alpaca.change(&[aapl()], &[contract()]).expect("in place");
        assert_eq!(messages.len(), 1);
        let removed: Value = serde_json::from_str(&messages[0]).unwrap();
        assert_eq!(
            removed,
            json!({"action": "unsubscribe", "trades": ["AAPL"]})
        );
    }

    #[test]
    fn a_signed_in_account_authenticates_the_socket_with_its_token() {
        let rig = Rig::new();
        rig.credentials.save_alpaca_token("the-token");
        let alpaca = Alpaca::new(&rig.context());
        assert!(alpaca.available());
        let (session, _) = alpaca.open(&[aapl()]);
        let auth: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            auth,
            json!({"action": "auth", "key": "oauth", "secret": "the-token"}),
            "the socket reads a sign-in's token under the literal `oauth` key"
        );
    }

    #[test]
    fn only_a_venue_with_a_login_has_a_usable_socket_and_it_carries_the_markets_readers_name() {
        let bare = Alpaca::new(&Rig::new().context());
        assert!(!bare.available());
        assert!(bare.named_only());

        let rig = Rig::new();
        let alpaca = venue(&rig);
        assert!(alpaca.available());
        assert!(alpaca.named_only());
    }
}
