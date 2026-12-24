use super::*;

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

fn waiting(then: &[&str], pointer: &str, equals: &str) -> StreamSettings {
    let mut held = settings("wss://api.test/ws");
    held.auth = Auth::Message;
    held.send = vec![r#"{"op":"auth","key":"{secret}"}"#.to_owned()];
    held.then = then.iter().map(|message| (*message).to_owned()).collect();
    held.after = Some(Reply {
        pointer: pointer.to_owned(),
        equals: equals.to_owned(),
    });
    held
}

#[test]
fn what_waits_for_a_reply_goes_once_when_it_comes_with_the_secret_in_place() {
    let held = waiting(
        &[r#"{"op":"again","key":"{secret}"}"#, r#"{"op":"sub"}"#],
        "/state",
        "AUTHORIZED",
    );
    assert_eq!(held.validate(), Ok(()));
    // Only what is not waiting for anything goes at once.
    assert_eq!(held.opening(Some("k")).unwrap().len(), 1);
    let mut follow_up = held.follow_up(Some("a\"b")).unwrap();
    assert!(follow_up.heard("not json").is_empty());
    assert!(follow_up.heard(r#"{"state":"UNAUTHORIZED"}"#).is_empty());
    assert!(follow_up.heard(r#"{"other":"AUTHORIZED"}"#).is_empty());
    assert_eq!(
        follow_up.heard(r#"{"type":"AUTH_STATE","state":"AUTHORIZED"}"#),
        [r#"{"op":"again","key":"a\"b"}"#, r#"{"op":"sub"}"#]
    );
    assert!(follow_up.heard(r#"{"state":"AUTHORIZED"}"#).is_empty());
    // A number or a flag is compared as it is written.
    let mut by_number = waiting(&["{}"], "/ok", "1").follow_up(Some("k")).unwrap();
    assert_eq!(by_number.heard(r#"{"ok":1}"#), ["{}"]);
    let mut by_flag = waiting(&["{}"], "/ok", "true")
        .follow_up(Some("k"))
        .unwrap();
    assert_eq!(by_flag.heard(r#"{"ok":true}"#), ["{}"]);
    // Nothing to wait for: nothing is said later, whatever the server sends.
    let mut none = settings("wss://api.test/ws").follow_up(None).unwrap();
    assert!(none.heard(r#"{"state":"AUTHORIZED"}"#).is_empty());
}

#[test]
fn a_wait_needs_a_reply_and_something_to_send_and_never_a_written_secret() {
    let mut held = waiting(&["{}"], "/state", "AUTHORIZED");
    held.after = None;
    assert_eq!(
        held.validate(),
        Err(RestError::Reply),
        "messages never sent"
    );
    let mut held = waiting(&[], "/state", "AUTHORIZED");
    assert_eq!(held.validate(), Err(RestError::Reply), "nothing to send");
    held.then = vec!["{}".to_owned()];
    assert_eq!(held.validate(), Ok(()));
    held.after.as_mut().unwrap().pointer = "state".to_owned();
    assert_eq!(held.validate(), Err(RestError::Reply), "not a JSON Pointer");
    held.after.as_mut().unwrap().pointer = "/state".to_owned();
    held.after.as_mut().unwrap().equals.clear();
    assert_eq!(held.validate(), Err(RestError::Reply), "no value");
    let held = waiting(&[r#"{"apiKey":"abc123"}"#], "/state", "AUTHORIZED");
    assert_eq!(
        held.validate(),
        Err(RestError::SecretInMessage("apiKey".to_owned()))
    );
    // A setup saved before there was a wait reads as one without.
    let old: StreamSettings = serde_json::from_str(r#"{"url":"wss://api.test/ws"}"#).unwrap();
    assert_eq!((old.then.is_empty(), old.after), (true, None));
}
