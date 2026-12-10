use super::{Client, Subscription};
use crate::ctrader::tests::{demo_login, serve_login, wait_until};
use crate::ctrader::wire::payload_type;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::json;
use std::time::Duration;

const SOON: Duration = Duration::from_secs(10);

fn client(rig: &Rig) -> Client {
    serve_login(rig);
    Client::new(&rig.context())
}

#[test]
fn authentication_comes_first_and_every_request_carries_the_account() {
    let rig = Rig::new();
    let client = client(&rig);
    rig.sockets.on(
        payload_type::ASSET_LIST_REQ,
        payload_type::ASSET_LIST_RES,
        json!({ "asset": [] }),
    );

    client
        .call(&demo_login(), payload_type::ASSET_LIST_REQ, json!({}))
        .expect("answered");

    let order: Vec<u32> = rig
        .sockets
        .sent()
        .iter()
        .map(|said| said.payload_type)
        .collect();
    assert_eq!(
        order,
        [
            payload_type::APPLICATION_AUTH_REQ,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            payload_type::ACCOUNT_AUTH_REQ,
            payload_type::ASSET_LIST_REQ,
        ]
    );
    assert_eq!(
        rig.sockets.sent_of(payload_type::ASSET_LIST_REQ)[0]["ctidTraderAccountId"],
        json!(42_001)
    );
    assert!(rig.sockets.urls()[0].contains("demo."));
}

#[test]
fn an_expired_token_is_renewed_saved_and_the_session_kept() {
    let rig = Rig::new();
    let client = client(&rig);
    rig.credentials.save_ctrader(demo_login());
    rig.sockets
        .on(
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            payload_type::OA_ERROR_RES,
            json!({ "errorCode": "OA_AUTH_TOKEN_EXPIRED" }),
        )
        .on(
            payload_type::REFRESH_TOKEN_REQ,
            payload_type::REFRESH_TOKEN_RES,
            json!({ "accessToken": "atok2", "refreshToken": "rtok2" }),
        );

    assert_eq!(client.account(&demo_login()), Ok(42_001));

    let renewals = rig.credentials.renewals();
    assert_eq!(renewals.len(), 1);
    assert_eq!(renewals[0].0, demo_login());
    assert_eq!(renewals[0].1.access_token, "atok2");
    // Whoever reads the saved pair now is served by the same connection.
    let renewed = renewals[0].1.clone();
    assert_eq!(client.account(&renewed), Ok(42_001));
    assert_eq!(rig.sockets.urls().len(), 1);
}

#[test]
fn a_refused_login_is_answered_with_why() {
    let rig = Rig::new();
    let client = client(&rig);
    rig.sockets.on(
        payload_type::APPLICATION_AUTH_REQ,
        payload_type::OA_ERROR_RES,
        json!({ "errorCode": "CH_CLIENT_AUTH_FAILURE" }),
    );

    assert_eq!(
        client.account(&demo_login()).unwrap_err().kind,
        ErrorKind::Unauthorized
    );
}

#[test]
fn watchers_of_a_symbol_share_one_subscription_and_the_newest_price() {
    let rig = Rig::new();
    let client = client(&rig);
    let first = client.watch(&demo_login());
    first.follow(vec![Subscription::Spots(1)]);
    wait_until(|| {
        !rig.sockets
            .sent_of(payload_type::SUBSCRIBE_SPOTS_REQ)
            .is_empty()
    });
    rig.sockets.push(
        payload_type::SPOT_EVENT,
        json!({ "symbolId": 1, "bid": 108_500 }),
    );
    let spot = first.next(SOON).expect("open").expect("price");
    assert_eq!(spot.bid, Some(108_500));

    let second = client.watch(&demo_login());
    second.follow(vec![Subscription::Spots(1)]);
    let known = second.next(SOON).expect("open").expect("the price known");
    assert_eq!(known.bid, Some(108_500));
    assert_eq!(
        rig.sockets.sent_of(payload_type::SUBSCRIBE_SPOTS_REQ).len(),
        1
    );

    drop(first);
    drop(second);
    wait_until(|| {
        !rig.sockets
            .sent_of(payload_type::UNSUBSCRIBE_SPOTS_REQ)
            .is_empty()
    });
    assert!(client.spot(&demo_login(), 1).is_none(), "no longer current");
}

#[test]
fn a_lost_account_session_is_made_again_with_its_subscriptions_and_requests() {
    let rig = Rig::new();
    let client = client(&rig);
    let watch = client.watch(&demo_login());
    watch.follow(vec![Subscription::Trendbars(1, "M1")]);
    wait_until(|| {
        !rig.sockets
            .sent_of(payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ)
            .is_empty()
    });

    // The first request gets no answer before the account is disconnected.
    std::thread::scope(|scope| {
        let call =
            scope.spawn(|| client.call(&demo_login(), payload_type::ASSET_LIST_REQ, json!({})));
        wait_until(|| !rig.sockets.sent_of(payload_type::ASSET_LIST_REQ).is_empty());
        rig.sockets.always(
            payload_type::ASSET_LIST_REQ,
            payload_type::ASSET_LIST_RES,
            json!({ "asset": [] }),
        );
        rig.sockets.push(
            payload_type::ACCOUNT_DISCONNECT_EVENT,
            json!({ "ctidTraderAccountId": 42_001 }),
        );
        call.join().expect("thread").expect("asked again");
    });

    assert_eq!(rig.sockets.urls().len(), 2);
    wait_until(|| {
        rig.sockets
            .sent_of(payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ)
            .len()
            == 2
    });
}

#[test]
fn another_login_takes_the_session_over_and_old_watchers_are_told() {
    let rig = Rig::new();
    let client = client(&rig);
    let watch = client.watch(&demo_login());
    let other = CTraderCredentials {
        access_token: "someone else's".into(),
        refresh_token: "theirs".into(),
        ..demo_login()
    };

    assert_eq!(client.account(&other), Ok(42_001));

    assert!(!watch.serves(&demo_login()));
    assert!(watch.next(Duration::ZERO).is_err());
}
