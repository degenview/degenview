use super::*;
use serde_json::json;

fn settings(url: &str) -> StreamSettings {
    StreamSettings {
        url: url.to_owned(),
        ..StreamSettings::default()
    }
}

#[test]
fn only_websocket_addresses_and_tls_beyond_this_computer() {
    assert_eq!(settings("wss://api.test/ws").validate(), Ok(()));
    assert_eq!(settings("ws://127.0.0.1:9/ws").validate(), Ok(()));
    assert_eq!(
        settings("ws://api.test/ws").validate(),
        Err(RestError::PlainHttp)
    );
    assert_eq!(
        settings("https://api.test/ws").validate(),
        Err(RestError::Address)
    );
    assert_eq!(
        settings("wss://u:p@api.test/ws").validate(),
        Err(RestError::CredentialsInAddress)
    );
    assert_eq!(
        settings("wss://api.test/ws?token=1").validate(),
        Err(RestError::SecretInAddress("token".to_owned()))
    );
}

#[test]
fn a_secret_goes_into_the_handshake_or_into_a_message() {
    let mut held = settings("wss://api.test:8443/ws");
    held.auth = Auth::Bearer;
    let handshake = held.handshake(Some("k3y-k3y")).unwrap();
    assert_eq!(
        (handshake.host.as_str(), handshake.port),
        ("api.test", 8443)
    );
    assert_eq!(handshake.headers[0].1, "Bearer k3y-k3y");
    assert!(!format!("{handshake:?}").contains("k3y"));
    assert_eq!(held.origin().as_deref(), Some("https://api.test:8443"));

    held.auth = Auth::Message;
    held.send = vec![r#"{"op":"auth","key":"{secret}"}"#.to_owned()];
    assert_eq!(held.handshake(Some("k")).unwrap().headers, []);
    assert_eq!(
        held.opening(Some("a\"b")).unwrap(),
        [r#"{"op":"auth","key":"a\"b"}"#]
    );
    assert_eq!(held.opening(None), Err(RestError::NoSecret));
}

#[test]
fn a_secret_written_into_a_message_is_refused() {
    let mut held = settings("wss://api.test/ws");
    held.send = vec![r#"{"args":[{"apiKey":"abc123"}]}"#.to_owned()];
    assert_eq!(
        held.validate(),
        Err(RestError::SecretInMessage("apiKey".to_owned()))
    );
}

#[test]
fn rows_are_taken_from_messages_and_the_rest_is_passed_over() {
    let mut held = settings("wss://api.test/ws");
    let mut flat = Listener::new(&held, "t");
    assert_eq!(flat.take("hello").count, 0);
    assert_eq!(flat.take(r#"{"result":null,"id":1}"#).count, 0);
    assert_eq!(
        flat.take("{\n \"t\": 1,\n \"p\": 2\n}").rows,
        b"{\"p\":2,\"t\":1}\n"
    );
    assert_eq!(flat.take(r#"[{"t":1},{"t":2}]"#).count, 2);
    assert_eq!(flat.take("[1,2,3]").rows, b"[1,2,3]\n");

    held.rows = "/data".to_owned();
    let mut nested = Listener::new(&held, "t");
    assert_eq!(nested.take(r#"{"type":"ping"}"#).count, 0);
    assert_eq!(nested.take(r#"{"data":[[1,5],[2,6]]}"#).count, 2);
}

#[test]
fn what_dxlink_takes_back_is_no_row() {
    let settings = StreamSettings {
        rows: "/data".into(),
        ..settings("wss://demo.dxfeed.com/market-data/dxlink-ws")
    };
    let message =
        |kind: &str, flags: &[u32]| {
            let data: Vec<_> = flags
            .iter()
            .map(|flags| {
                // As the demo server writes them: no price in what is taken back.
                let close = if flags & 2 == 0 { json!(730.91) } else { json!("NaN") };
                json!({"eventSymbol": "SPY{=5m}", "eventFlags": flags, "time": 1, "close": close})
            })
            .collect();
            json!({"type": kind, "channel": 1, "data": data}).to_string()
        };
    let mut listener = Listener::new(&settings, "time");
    // Begins a snapshot, more to come, ends it, ends it early, and a plain change: all are bars.
    assert_eq!(
        listener
            .take(&message("FEED_DATA", &[5, 1, 8, 16, 0]))
            .count,
        5
    );
    let mixed = listener.take(&message("FEED_DATA", &[1, 3, 10, 11, 0]));
    assert_eq!(mixed.count, 2);
    assert!(!String::from_utf8(mixed.rows).unwrap().contains("NaN"));
    // A message of nothing else holds no rows, rather than rows that cannot be read.
    assert_eq!(listener.take(&message("FEED_DATA", &[2])), Taken::default());
    // Another protocol's column of that name means what its server says.
    assert_eq!(listener.take(&message("candles", &[2, 0])).count, 2);
}

#[test]
fn missed_messages_show_in_the_sequence() {
    let mut held = settings("wss://api.test/ws");
    held.sequence = "/seq".to_owned();
    let mut listener = Listener::new(&held, "t");
    let missed = |listener: &mut Listener, number: u64| {
        listener
            .take(&format!(r#"{{"seq":{number},"t":1}}"#))
            .missed
    };
    assert_eq!(missed(&mut listener, 7), 0);
    assert_eq!(missed(&mut listener, 8), 0);
    assert_eq!(missed(&mut listener, 11), 2);
    // A repeat is not a gap.
    assert_eq!(missed(&mut listener, 11), 0);
}

#[test]
fn a_proposal_is_made_from_the_shape_most_rows_have() {
    let lines = b"{\"result\":null,\"id\":1}\n{\"p\":1,\"t\":2}\n{\"p\":3,\"t\":4}\n";
    assert_eq!(
        common_shape(lines),
        b"{\"p\":1,\"t\":2}\n{\"p\":3,\"t\":4}\n"
    );
    // One of each: the later one.
    assert_eq!(common_shape(b"{\"hello\":1}\n[1,2]\n"), b"[1,2]\n");
    assert_eq!(common_shape(b""), b"");
}

#[test]
fn a_heartbeat_is_a_message_without_the_secret_every_so_many_seconds() {
    let with = |message: &str, every_secs: u64| {
        let mut held = settings("wss://api.test/ws");
        held.heartbeat = Some(Heartbeat {
            message: message.to_owned(),
            every_secs,
        });
        held.validate()
    };
    assert_eq!(with(r#"{"type":"KEEPALIVE"}"#, 30), Ok(()));
    assert_eq!(with("ping", 1), Ok(()));
    assert_eq!(with("ping", 3600), Ok(()));
    for refused in [
        with("", 30),
        with("  ", 30),
        with("ping", 0),
        with("ping", 3601),
    ] {
        assert_eq!(refused, Err(RestError::Heartbeat));
    }
    // The key is never sent in it: not as the placeholder, and not written out.
    assert_eq!(
        with(r#"{"token":"{secret}"}"#, 30),
        Err(RestError::Heartbeat)
    );
    assert_eq!(
        with(r#"{"api_key":"abc123"}"#, 30),
        Err(RestError::SecretInMessage("api_key".to_owned()))
    );
}

#[test]
fn a_setup_without_a_heartbeat_reads_as_before() {
    let held: StreamSettings = serde_json::from_str(r#"{"url":"wss://api.test/ws"}"#).unwrap();
    assert_eq!(held.heartbeat, None);
    let held = StreamSettings {
        heartbeat: Some(Heartbeat {
            message: "ping".to_owned(),
            every_secs: 20,
        }),
        ..settings("wss://api.test/ws")
    };
    let text = serde_json::to_string(&held).unwrap();
    assert_eq!(serde_json::from_str::<StreamSettings>(&text).unwrap(), held);
}
