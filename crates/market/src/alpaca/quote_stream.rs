//! Alpaca's stock ticker socket: `wss://stream.data.alpaca.markets/v2/iex`, trades of the IEX
//! feed, which is the real-time feed on every plan. One connection and one signed subscription;
//! the free plan carries 30 symbols, and only the focused row is subscribed (see
//! [`QuoteStream::focused_only`]).
//!
//! Authentication is a message sent on the open connection, not a header (`Session::subscribe`),
//! so the same messages go out again after every reconnect. The stock feed is JSON whatever the
//! content type, unlike the option stream, so its messages are text.

use super::Alpaca;
use crate::ports::credentials::AlpacaAuth;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use crate::venue::ticker::number;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::option;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

const STREAM_URL: &str = "wss://stream.data.alpaca.markets/v2/iex";
const STREAM_HOST: &str = "stream.data.alpaca.markets";

/// How long a quiet socket is believed before it is reopened. A thin stock may not trade for
/// minutes; the poll beside the stream keeps its row priced in the meantime.
const MAX_SILENCE: Duration = Duration::from_secs(600);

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

fn session(products: &[VenueSymbol], auth: Option<&AlpacaAuth>) -> Session {
    Session {
        url: STREAM_URL.to_owned(),
        host: STREAM_HOST.to_owned(),
        port: 443,
        subscribe: vec![
            auth_message(auth),
            json!({"action": "subscribe", "trades": shares(products)}).to_string(),
        ],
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

fn tick(message: &Value) -> Option<StreamTick> {
    if message.get("T")?.as_str()? != "t" {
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
        (session(products, auth.as_ref()), parse_ticks)
    }

    fn available(&self) -> bool {
        self.credentials.alpaca_configured()
    }

    fn focused_only(&self) -> bool {
        true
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
        assert_eq!(session.max_data_silence, Duration::from_secs(600));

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
    fn only_a_venue_with_a_login_has_a_usable_socket_and_only_the_focused_row_streams() {
        let bare = Alpaca::new(&Rig::new().context());
        assert!(!bare.available());
        assert!(bare.focused_only());

        let rig = Rig::new();
        let alpaca = venue(&rig);
        assert!(alpaca.available());
        assert!(alpaca.focused_only());
    }
}
