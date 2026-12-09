use super::*;
use std::net::TcpListener;

fn demo_login() -> CTraderCredentials {
    CTraderCredentials {
        client_id: "cid".into(),
        client_secret: "csec".into(),
        access_token: "atok-old".into(),
        refresh_token: "rtok-old".into(),
        account_id: String::new(),
        environment: CTraderEnvironment::Demo,
    }
}

fn local_transport(port: u16) -> CTraderTransport {
    let url = format!("ws://127.0.0.1:{port}");
    CTraderTransport::with_connector(Arc::new(move |_| {
        let stream = TcpStream::connect(format!("127.0.0.1:{port}"))
            .map_err(|err| net_err(err.to_string()))?;
        let (mut socket, _) = tungstenite::client(&url, MaybeTlsStream::Plain(stream))
            .map_err(|err| net_err(err.to_string()))?;
        ws::configure_timeout(&mut socket, WORKER_POLL_TIMEOUT)
            .map_err(|err| net_err(err.to_string()))?;
        Ok((socket, ws::Route::current()))
    }))
}

#[test]
fn test_connection_runs_sequential_auth_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(stream).unwrap();
        let mut order = Vec::new();
        while let Ok(msg) = ws.read() {
            let Message::Text(text) = msg else { continue };
            let (id, pt, _) = decode_envelope(text.as_str()).unwrap();
            order.push(pt);
            let msg_id = id.unwrap();
            let (res_type, res_payload) = match pt {
                payload_type::APPLICATION_AUTH_REQ => {
                    (payload_type::APPLICATION_AUTH_RES, json!({}))
                }
                payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ => (
                    payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_RES,
                    json!({
                        "ctidTraderAccount": [
                            { "ctidTraderAccountId": 5005, "traderLogin": 7007, "isLive": false }
                        ]
                    }),
                ),
                payload_type::ACCOUNT_AUTH_REQ => (
                    payload_type::ACCOUNT_AUTH_RES,
                    json!({ "ctidTraderAccountId": 5005 }),
                ),
                _ => break,
            };
            ws.send(Message::Text(
                json!({ "clientMsgId": msg_id, "payloadType": res_type, "payload": res_payload })
                    .to_string()
                    .into(),
            ))
            .unwrap();
            if pt == payload_type::ACCOUNT_AUTH_REQ {
                break;
            }
        }
        order
    });

    let transport = local_transport(port);
    let account = transport.test_connection(&demo_login()).expect("test conn");
    assert_eq!(account, 5005);
    assert_eq!(
        server.join().unwrap(),
        [
            payload_type::APPLICATION_AUTH_REQ,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            payload_type::ACCOUNT_AUTH_REQ,
        ]
    );
}

#[test]
fn handshake_refreshes_expired_token_and_persists_new_pair() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(stream).unwrap();
        let mut saw_refreshed = false;
        while let Ok(msg) = ws.read() {
            let Message::Text(text) = msg else { continue };
            let (id, pt, payload) = decode_envelope(text.as_str()).unwrap();
            let msg_id = id.unwrap();
            let (res_type, res_payload) = match pt {
                payload_type::APPLICATION_AUTH_REQ => {
                    (payload_type::APPLICATION_AUTH_RES, json!({}))
                }
                payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ => {
                    if payload["accessToken"] == "atok-old" {
                        (
                            payload_type::OA_ERROR_RES,
                            json!({ "errorCode": "OA_AUTH_TOKEN_EXPIRED" }),
                        )
                    } else {
                        saw_refreshed = payload["accessToken"] == "atok-new";
                        (
                            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_RES,
                            json!({ "ctidTraderAccount": [{ "ctidTraderAccountId": 9009, "isLive": false }] }),
                        )
                    }
                }
                payload_type::REFRESH_TOKEN_REQ => {
                    assert_eq!(payload["refreshToken"], "rtok-old");
                    (
                        payload_type::REFRESH_TOKEN_RES,
                        json!({ "accessToken": "atok-new", "refreshToken": "rtok-new" }),
                    )
                }
                payload_type::ACCOUNT_AUTH_REQ => {
                    assert_eq!(payload["accessToken"], "atok-new");
                    (payload_type::ACCOUNT_AUTH_RES, json!({}))
                }
                _ => break,
            };
            ws.send(Message::Text(
                json!({ "clientMsgId": msg_id, "payloadType": res_type, "payload": res_payload })
                    .to_string()
                    .into(),
            ))
            .unwrap();
            if pt == payload_type::ACCOUNT_AUTH_REQ {
                break;
            }
        }
        saw_refreshed
    });

    let transport = local_transport(port);
    let saved = Arc::new(Mutex::new(None));
    let saved_cb = Arc::clone(&saved);
    transport.set_token_persist(Arc::new(move |creds| {
        *lock(&saved_cb) = Some(creds.clone());
    }));

    let account = transport.test_connection(&demo_login()).expect("refreshed");
    assert_eq!(account, 9009);
    assert!(server.join().unwrap());
    let persisted = lock(&saved).clone().expect("persisted refreshed creds");
    assert_eq!(persisted.access_token, "atok-new");
    assert_eq!(persisted.refresh_token, "rtok-new");
}

#[test]
fn multiplexed_session_refcounts_subscriptions_and_routes_spots_and_rpcs() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (server_seen_tx, server_seen_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(stream).unwrap();
        let mut sub_seq = Vec::new();
        while let Ok(msg) = ws.read() {
            let Message::Text(text) = msg else { continue };
            let (id, pt, payload) = decode_envelope(text.as_str()).unwrap();
            let msg_id = id.unwrap();
            match pt {
                payload_type::APPLICATION_AUTH_REQ => {
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::APPLICATION_AUTH_RES, "payload": {} }).to_string().into()
                    )).unwrap();
                }
                payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ => {
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_RES, "payload": { "ctidTraderAccount": [{ "ctidTraderAccountId": 101, "isLive": false }] } }).to_string().into()
                    )).unwrap();
                }
                payload_type::ACCOUNT_AUTH_REQ => {
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::ACCOUNT_AUTH_RES, "payload": {} }).to_string().into()
                    )).unwrap();
                }
                payload_type::SYMBOLS_LIST_REQ => {
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::SYMBOLS_LIST_RES, "payload": { "symbol": [{ "symbolId": 1, "symbolName": "EURUSD" }] } }).to_string().into()
                    )).unwrap();
                }
                payload_type::SUBSCRIBE_SPOTS_REQ => {
                    sub_seq.push((pt, payload.clone()));
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::SUBSCRIBE_SPOTS_RES, "payload": {} }).to_string().into()
                    )).unwrap();
                }
                payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ => {
                    sub_seq.push((pt, payload.clone()));
                    ws.send(Message::Text(
                        json!({ "clientMsgId": msg_id, "payloadType": payload_type::SUBSCRIBE_LIVE_TRENDBAR_RES, "payload": {} }).to_string().into()
                    )).unwrap();
                    ws.send(Message::Text(
                        json!({
                            "payloadType": payload_type::SPOT_EVENT,
                            "payload": { "ctidTraderAccountId": 101, "symbolId": 1, "bid": 108_520, "timestamp": 1_794_830_400_000_i64 }
                        }).to_string().into()
                    )).unwrap();
                }
                payload_type::UNSUBSCRIBE_LIVE_TRENDBAR_REQ => {
                    sub_seq.push((pt, payload.clone()));
                    let _ = server_seen_tx.send(sub_seq.clone());
                    break;
                }
                _ => {}
            }
        }
    });

    let transport = local_transport(port);
    let login = demo_login();
    let (res_type, res) = transport
        .request(
            &login,
            payload_type::SYMBOLS_LIST_REQ,
            json!({ "ctidTraderAccountId": 101 }),
        )
        .expect("rpc");
    assert_eq!(res_type, payload_type::SYMBOLS_LIST_RES);
    assert_eq!(res["symbol"][0]["symbolName"], "EURUSD");

    // Two streams both referencing symbol 1: Spots and Trendbars share the spot subscription!
    let (spot_run, _) =
        transport.open_stream(&login, vec![CTraderSubscription::Spots { symbol_id: 1 }]);
    let (tb_run, _) = transport.open_stream(
        &login,
        vec![CTraderSubscription::Trendbars {
            symbol_id: 1,
            period: "M1",
        }],
    );

    let spot_stop = Arc::new(AtomicBool::new(false));
    let tb_stop = Arc::new(AtomicBool::new(false));
    let (spot_tx, spot_rx) = mpsc::channel();
    let (tb_tx, tb_rx) = mpsc::channel();

    let s1 = Arc::clone(&spot_stop);
    let h1 = std::thread::spawn(move || {
        spot_run(
            &s1,
            Box::new(move |ev| {
                let _ = spot_tx.send(ev);
                false
            }),
        );
    });
    let s2 = Arc::clone(&tb_stop);
    let h2 = std::thread::spawn(move || {
        tb_run(
            &s2,
            Box::new(move |ev| {
                let _ = tb_tx.send(ev);
                false
            }),
        );
    });

    assert_eq!(
        spot_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .symbol_id,
        1
    );
    assert_eq!(
        tb_rx.recv_timeout(Duration::from_secs(5)).unwrap().bid,
        Some(108_520)
    );
    h1.join().unwrap();
    h2.join().unwrap();

    // Spot subscriber finished and Trendbars finished -> UNSUBSCRIBE_LIVE_TRENDBAR_REQ was sent,
    // and SUBSCRIBE_SPOTS_REQ was sent only once despite both Spots + Trendbars asking symbol 1.
    let seq = server_seen_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let spot_subs = seq
        .iter()
        .filter(|(pt, _)| *pt == payload_type::SUBSCRIBE_SPOTS_REQ)
        .count();
    assert_eq!(spot_subs, 1);
    assert!(
        seq.iter()
            .any(|(pt, _)| *pt == payload_type::UNSUBSCRIBE_LIVE_TRENDBAR_REQ)
    );
    let _ = server.join();
}
