use super::pkce::{Proof, base64url};
use super::*;
use std::io::Write;
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Mutex;

#[test]
fn base64url_matches_the_rfc_7636_example() {
    // RFC 7636 appendix B: the verifier's bytes and the challenge made of its SHA-256.
    let octets = [
        116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212, 37,
        77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
    ];
    let verifier = base64url(&octets);
    assert_eq!(verifier, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
    let proof = Proof::from_bytes(&octets, &[0; 16]);
    assert_eq!(proof.verifier, verifier);
    assert_eq!(
        proof.challenge,
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn base64url_has_no_padding_and_only_its_alphabet() {
    assert_eq!(base64url(b""), "");
    assert_eq!(base64url(b"f"), "Zg");
    assert_eq!(base64url(b"fo"), "Zm8");
    assert_eq!(base64url(b"foo"), "Zm9v");
    assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
}

#[test]
fn a_proof_fits_what_the_auth_service_accepts() {
    let proof = Proof::new().unwrap();
    let alphabet = |text: &str| {
        text.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    };
    // `degenview/auth`: a 43 character challenge, a verifier of 43 to 128, a state of 16 to 128.
    assert_eq!(proof.challenge.len(), 43);
    assert!((43..=128).contains(&proof.verifier.len()));
    assert!((16..=128).contains(&proof.state.len()));
    assert!(alphabet(&proof.challenge) && alphabet(&proof.verifier) && alphabet(&proof.state));
    let other = Proof::new().unwrap();
    assert_ne!(proof.verifier, other.verifier);
    assert_ne!(proof.state, other.state);
}

/// The outside world of a sign-in, and what was asked of it.
#[derive(Default)]
struct Fake {
    exchanged: Mutex<Vec<(String, String, String)>>,
    checked: Mutex<Vec<String>>,
    saved: Mutex<Vec<AlpacaSignIn>>,
    refuse_exchange: bool,
    refuse_check: bool,
    refuse_save: bool,
}

impl Steps for Fake {
    fn exchange(&self, auth: &str, grant: &str, verifier: &str) -> Result<AlpacaSignIn, Failure> {
        self.exchanged.lock().unwrap().push((
            auth.to_owned(),
            grant.to_owned(),
            verifier.to_owned(),
        ));
        if self.refuse_exchange {
            return Err(Failure::Expired);
        }
        Ok(AlpacaSignIn {
            access_token: "the-token".to_owned(),
            scope: "data".to_owned(),
        })
    }

    fn check(&self, access_token: &str) -> Result<(), Failure> {
        self.checked.lock().unwrap().push(access_token.to_owned());
        if self.refuse_check {
            return Err(Failure::NotAccepted(ProviderError::new(
                degenview_market_core::DataSource::Alpaca,
                degenview_market::error::ErrorKind::Unauthorized,
            )));
        }
        Ok(())
    }

    fn save(&self, sign_in: &AlpacaSignIn) -> Result<(), Failure> {
        if self.refuse_save {
            return Err(Failure::NotSaved("locked".to_owned()));
        }
        self.saved.lock().unwrap().push(sign_in.clone());
        Ok(())
    }
}

/// Opens the address `begin` gave, as the browser does after Alpaca: a request to the loopback
/// listener at the port in it, carrying `answer` and the attempt's own state.
fn come_back(sign_in: &SignIn, answer: &str) {
    let url = sign_in.url();
    let query = url.split_once('?').unwrap().1;
    let value = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
            .unwrap()
            .to_owned()
    };
    let port: u16 = value("port").parse().unwrap();
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    write!(
        stream,
        "GET /callback?{answer}&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        value("state")
    )
    .unwrap();
    let mut page = String::new();
    std::io::Read::read_to_string(&mut stream, &mut page).unwrap();
}

fn finished(mut sign_in: SignIn) -> Result<AlpacaSignIn, Failure> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(outcome) = sign_in.poll() {
            return outcome;
        }
        assert!(Instant::now() < deadline, "the sign-in never ended");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_address_to_open_names_the_service_the_port_the_challenge_and_the_state() {
    let sign_in = begin_with(
        None,
        "https://auth.example".to_owned(),
        Arc::new(Fake::default()),
    )
    .unwrap();
    let (path, query) = sign_in.url().split_once('?').unwrap();
    assert_eq!(path, "https://auth.example/alpaca/login/");
    let names: Vec<&str> = query
        .split('&')
        .map(|pair| pair.split_once('=').unwrap().0)
        .collect();
    assert_eq!(names, ["port", "challenge", "state"]);
    assert!(!query.contains("verifier"), "the verifier stays here");
    sign_in.cancel();
    assert!(matches!(finished(sign_in), Err(Failure::Cancelled)));
}

#[test]
fn an_approved_sign_in_swaps_the_grant_checks_the_token_and_saves_it_in_that_order() {
    let steps = Arc::new(Fake::default());
    let sign_in = begin_with(None, "https://auth.example".to_owned(), steps.clone()).unwrap();
    come_back(&sign_in, "grant=the-grant");
    let saved = finished(sign_in).expect("a sign-in");
    assert_eq!(saved.access_token, "the-token");
    let exchanged = steps.exchanged.lock().unwrap();
    assert_eq!(exchanged.len(), 1);
    assert_eq!(exchanged[0].0, "https://auth.example");
    assert_eq!(exchanged[0].1, "the-grant");
    assert_eq!(exchanged[0].2.len(), 43, "the verifier goes with the grant");
    assert_eq!(*steps.checked.lock().unwrap(), ["the-token"]);
    assert_eq!(steps.saved.lock().unwrap().len(), 1);
}

#[test]
fn a_token_alpaca_refuses_for_market_data_is_never_saved() {
    let steps = Arc::new(Fake {
        refuse_check: true,
        ..Fake::default()
    });
    let sign_in = begin_with(None, String::new(), steps.clone()).unwrap();
    come_back(&sign_in, "grant=g");
    assert!(matches!(finished(sign_in), Err(Failure::NotAccepted(_))));
    assert!(steps.saved.lock().unwrap().is_empty());
}

#[test]
fn a_refused_exchange_asks_nothing_more_and_a_failed_save_is_reported() {
    let steps = Arc::new(Fake {
        refuse_exchange: true,
        ..Fake::default()
    });
    let sign_in = begin_with(None, String::new(), steps.clone()).unwrap();
    come_back(&sign_in, "grant=g");
    assert!(matches!(finished(sign_in), Err(Failure::Expired)));
    assert!(steps.checked.lock().unwrap().is_empty());

    let steps = Arc::new(Fake {
        refuse_save: true,
        ..Fake::default()
    });
    let sign_in = begin_with(None, String::new(), steps).unwrap();
    come_back(&sign_in, "grant=g");
    assert!(matches!(finished(sign_in), Err(Failure::NotSaved(_))));
}

#[test]
fn saying_no_at_alpaca_asks_nothing() {
    let steps = Arc::new(Fake::default());
    let sign_in = begin_with(None, String::new(), steps.clone()).unwrap();
    come_back(&sign_in, "error=access_denied");
    assert!(matches!(finished(sign_in), Err(Failure::Denied)));
    assert!(steps.exchanged.lock().unwrap().is_empty());
}

#[test]
fn dropping_the_attempt_closes_the_listener() {
    let sign_in = begin_with(None, String::new(), Arc::new(Fake::default())).unwrap();
    let port: u16 = sign_in
        .url()
        .split("port=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .and_then(|port| port.parse().ok())
        .unwrap();
    drop(sign_in);
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
        assert!(Instant::now() < deadline, "the port is still open");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_token_answer_of_the_auth_service_is_read_by_status() {
    let token = |status, body| token_from_answer(status, body);
    let ok = token(200, r#"{"access_token":"abc","scope":"data"}"#).unwrap();
    assert_eq!(
        (ok.access_token.as_str(), ok.scope.as_str()),
        ("abc", "data")
    );
    let no_scope = token(200, r#"{"access_token":"abc","scope":null}"#).unwrap();
    assert_eq!(no_scope.scope, "data");
    assert!(matches!(token(200, "{}"), Err(Failure::Service(200))));
    assert!(matches!(token(200, "not json"), Err(Failure::Service(200))));
    assert!(matches!(
        token(200, r#"{"access_token":"  "}"#),
        Err(Failure::Service(200))
    ));
    assert!(matches!(
        token(400, r#"{"error":"invalid_grant"}"#),
        Err(Failure::Expired)
    ));
    assert!(matches!(
        token(
            400,
            r#"{"error":"provider_refused","code":"invalid_grant"}"#
        ),
        Err(Failure::Refused)
    ));
    assert!(matches!(token(400, "{}"), Err(Failure::Service(400))));
    for status in [404, 429, 500, 502] {
        assert!(matches!(token(status, ""), Err(Failure::Service(s)) if s == status));
    }
}

#[test]
fn the_development_override_must_be_an_http_address() {
    assert_eq!(auth_url_from(None), "https://auth.degenview.app");
    assert_eq!(
        auth_url_from(Some(" http://127.0.0.1:8080/ ")),
        "http://127.0.0.1:8080"
    );
    for refused in ["", "ftp://x", "auth.example", "javascript:alert(1)"] {
        assert_eq!(auth_url_from(Some(refused)), AUTH_URL, "{refused}");
    }
}
