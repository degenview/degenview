use super::*;
use degenview_market::ports::cache::CacheStore;
use std::time::Duration;

#[test]
fn the_venues_are_built_once_and_shared() {
    assert!(std::ptr::eq(venues(), venues()));
}

#[test]
fn the_apps_lookup_cache_keeps_what_a_venue_puts_in_it() {
    let cache: Arc<dyn CacheStore> = context().cache;
    assert!(
        cache
            .get::<Vec<String>>("wiring_test", "list", Duration::from_secs(60))
            .is_none()
    );
    cache.put("wiring_test", "list", &vec!["BTCUSDT".to_owned()]);
    let hit = cache
        .get::<Vec<String>>("wiring_test", "list", Duration::from_secs(60))
        .expect("what was put");
    assert_eq!(hit.value, ["BTCUSDT"]);
    assert!(hit.fresh);
    // Another shape is no answer.
    assert!(
        cache
            .get::<u32>("wiring_test", "list", Duration::from_secs(60))
            .is_none()
    );
}

mod transport {
    use super::super::http::{HostTurn, is_held, limiter, send, weight};
    use crate::service::net::http::{self, MAX_BODY_BYTES, Turn};
    use crate::service::net::rate_limit::{self, HostPause};
    use degenview_market::ports::http::{Error, Pace, Request, Retry};
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn binances_two_apis_keep_budgets_of_their_own_charged_by_weight() {
        let spot = Pace::Binance {
            futures: false,
            weight: 2,
        };
        let futures = Pace::Binance {
            futures: true,
            weight: 5,
        };
        assert!(std::ptr::eq(limiter(spot), rate_limit::binance(false)));
        assert!(std::ptr::eq(limiter(futures), rate_limit::binance(true)));
        assert!(!std::ptr::eq(limiter(spot), limiter(futures)));
        assert_eq!(
            (weight(spot), weight(futures), weight(Pace::Kraken)),
            (2, 5, 1)
        );
        // Only its own workers wait: a minute's sleep on any other would hold up other providers.
        assert!(is_held(futures, true));
        assert!(!is_held(futures, false));
    }

    /// A host's pause on a clock the test moves; what its turns slept, and how many were given.
    struct Paused {
        pause: HostPause,
        start: Instant,
        at: Cell<Duration>,
        slept: RefCell<Vec<Duration>>,
        /// What it was told the host had counted.
        spent: RefCell<Vec<usize>>,
    }

    impl Paused {
        fn new() -> Self {
            Self {
                pause: HostPause::new(),
                start: Instant::now(),
                at: Cell::new(Duration::ZERO),
                slept: RefCell::new(Vec::new()),
                spent: RefCell::new(Vec::new()),
            }
        }

        /// What `act` came to on one of the host's turns, with `budget` run as the wait for its
        /// budget.
        fn turn<T>(&self, budget: impl Fn(), act: impl FnOnce(&dyn Turn) -> T) -> T {
            act(&HostTurn {
                pause: &self.pause,
                now: || self.start + self.at.get(),
                sleep: |wait| {
                    self.slept.borrow_mut().push(wait);
                    self.at.set(self.at.get() + wait);
                },
                budget,
                spent: |used| self.spent.borrow_mut().push(used),
            })
        }

        /// The status an attempt made now fails with without being sent; `None` when it goes.
        fn denied(&self) -> Option<u16> {
            status_of(self.turn(|| {}, |turn| turn.take()))
        }

        fn refuse(&self, status: u16, retry_after: Option<Duration>) {
            self.turn(|| {}, |turn| turn.refused(status, retry_after));
        }
    }

    fn status_of(turn: Result<(), http::Error>) -> Option<u16> {
        match turn {
            Ok(()) => None,
            Err(http::Error::Status(status)) => Some(status),
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_refusal_pauses_every_request_to_the_host_for_as_long_as_it_asked() {
        let host = Paused::new();
        assert_eq!(host.denied(), None);
        host.refuse(429, Some(30 * SECOND));
        host.at.set(10 * SECOND);
        assert_eq!(host.denied(), Some(429));
        // Near its end the request waits out the rest and goes.
        host.at.set(27 * SECOND);
        assert_eq!(host.denied(), None);
        assert_eq!(*host.slept.borrow(), [3 * SECOND]);
    }

    #[test]
    fn a_request_that_waited_for_the_budget_while_the_host_refused_another_is_not_sent() {
        let host = Paused::new();
        let banned_meanwhile = || host.pause.refused(host.start, 418, 120 * SECOND);
        assert_eq!(
            status_of(host.turn(banned_meanwhile, |turn| turn.take())),
            Some(418)
        );
    }

    #[test]
    fn the_weight_binance_says_it_counted_is_passed_on_where_it_says_one() {
        let host = Paused::new();
        for (name, value) in [
            ("x-mbx-used-weight-1m", "1234"),
            ("x-mbx-used-weight-1m", "many"),
            ("x-other", "5"),
        ] {
            let header = |asked: &str| (asked == name).then(|| value.to_owned());
            host.turn(|| {}, |turn| turn.answered(&header));
        }
        assert_eq!(*host.spent.borrow(), [1_234]);
    }

    #[test]
    fn a_refusal_without_a_wait_pauses_the_host_for_a_minute_and_a_ban_for_two() {
        for (status, lasts) in [(429, 60), (418, 120)] {
            let host = Paused::new();
            host.refuse(status, None);
            host.at.set(Duration::from_secs(lasts - 10));
            assert_eq!(host.denied(), Some(status));
            host.at.set(Duration::from_secs(lasts + 1));
            assert_eq!(host.denied(), None);
        }
    }

    #[test]
    fn each_host_keeps_its_own_schedule() {
        assert!(std::ptr::eq(
            limiter(Pace::CoinGecko),
            rate_limit::coingecko()
        ));
        assert!(std::ptr::eq(
            limiter(Pace::GeckoTerminal),
            rate_limit::geckoterminal()
        ));
        assert!(std::ptr::eq(limiter(Pace::Kraken), rate_limit::kraken()));
        assert!(std::ptr::eq(limiter(Pace::Deriv), rate_limit::deriv()));
        assert!(std::ptr::eq(
            limiter(Pace::DerivHistory),
            rate_limit::deriv_history()
        ));
        assert!(std::ptr::eq(
            limiter(Pace::CryptoCap),
            rate_limit::crypto_cap()
        ));
        assert!(!std::ptr::eq(
            limiter(Pace::CryptoCap),
            limiter(Pace::Tiingo)
        ));
        for waits in [true, false] {
            assert!(std::ptr::eq(
                limiter(Pace::Alpaca { waits }),
                rate_limit::alpaca()
            ));
        }
        assert!(!std::ptr::eq(
            limiter(Pace::CoinGecko),
            limiter(Pace::GeckoTerminal)
        ));
        assert!(!std::ptr::eq(
            limiter(Pace::GeckoTerminal),
            limiter(Pace::Kraken)
        ));
        assert!(!std::ptr::eq(
            limiter(Pace::Kraken),
            limiter(Pace::CoinGecko)
        ));
    }

    #[test]
    fn a_budgets_later_requests_wait_only_where_a_thread_may() {
        assert!(is_held(Pace::Alpaca { waits: true }, true));
        assert!(!is_held(Pace::Alpaca { waits: true }, false));
        assert!(!is_held(Pace::Alpaca { waits: false }, true));
        // A host that spaces its requests keeps its gap whoever asks.
        assert!(is_held(Pace::Kraken, false));
        assert!(is_held(Pace::CryptoCap, false));
    }

    /// What `send` handed to the transport, and when the wait for the host's turn came.
    #[derive(Debug, Eq, PartialEq)]
    enum Step {
        Waited(Pace),
        Got {
            url: String,
            headers: Vec<(String, String)>,
            retry: http::Retry,
            limit: u64,
        },
    }

    fn steps_of(
        request: &Request<'_>,
        answer: Result<String, http::Error>,
    ) -> (Vec<Step>, Result<String, Error>) {
        let steps = RefCell::new(Vec::new());
        let result = send(
            request,
            |pace| steps.borrow_mut().push(Step::Waited(pace)),
            |url, headers, retry, limit| {
                steps.borrow_mut().push(Step::Got {
                    url: url.to_owned(),
                    headers: headers
                        .iter()
                        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                        .collect(),
                    retry,
                    limit,
                });
                answer
            },
        );
        (steps.into_inner(), result)
    }

    #[test]
    fn a_request_is_sent_as_it_was_made_under_the_transports_usual_limit() {
        let request = Request::get("https://example.test/a")
            .headers(&[("X-Key", "k")])
            .retry(Retry::Never);
        let (steps, result) = steps_of(&request, Ok("body".to_owned()));
        assert_eq!(result, Ok("body".to_owned()));
        assert_eq!(
            steps,
            [Step::Got {
                url: "https://example.test/a".to_owned(),
                headers: vec![("X-Key".to_owned(), "k".to_owned())],
                retry: http::Retry::Never,
                limit: MAX_BODY_BYTES,
            }],
            "no pace: no wait"
        );
        let (steps, _) = steps_of(&Request::get("https://example.test/b"), Ok(String::new()));
        assert!(matches!(
            steps[..],
            [Step::Got {
                retry: http::Retry::Transient,
                ..
            }]
        ));
    }

    #[test]
    fn a_body_limit_the_request_asks_for_is_the_one_the_transport_gets() {
        let request = Request::get("https://example.test/big").max_body_bytes(16 * 1024 * 1024);
        let (steps, _) = steps_of(&request, Ok(String::new()));
        assert!(matches!(
            steps[..],
            [Step::Got {
                limit: 16_777_216,
                ..
            }]
        ));
    }

    #[test]
    fn a_host_with_a_schedule_is_waited_for_before_the_request_is_sent() {
        let request = Request::get("https://example.test/c").paced(Pace::Kraken);
        let (steps, _) = steps_of(&request, Ok(String::new()));
        assert_eq!(steps[0], Step::Waited(Pace::Kraken));
        assert!(matches!(steps[1], Step::Got { .. }));
        assert_eq!(steps.len(), 2);
    }

    #[test]
    fn a_failure_reaches_the_venue_as_the_ports_own_error() {
        for (failure, told) in [
            (http::Error::Status(503), Error::Status(503)),
            (http::Error::BodyTooLarge(9), Error::BodyTooLarge(9)),
            (
                http::Error::Network("reset".to_owned()),
                Error::Network("reset".to_owned()),
            ),
        ] {
            let (_, result) = steps_of(&Request::get("https://example.test/d"), Err(failure));
            assert_eq!(result, Err(told));
        }
    }

    #[test]
    fn the_port_and_the_transport_agree_on_which_failures_may_pass() {
        let failures = (0..=700u16).map(http::Error::Status).chain([
            http::Error::BodyTooLarge(1),
            http::Error::Network("reset".to_owned()),
        ]);
        for failure in failures {
            let transient = failure.is_transient();
            assert_eq!(
                Error::from(failure.clone()).is_transient(),
                transient,
                "{failure:?}"
            );
        }
    }
}

mod credentials {
    use super::super::credentials::KeychainCredentials;
    use crate::service::keychain::api_keys::{
        AlpacaCredentials, AlpacaCredentialsStore, AlpacaSignIn, AlpacaSignInStore, ApiKeyStore,
        BITPANDA_KEY, CMC_KEY, MemoryBackend, OandaCredentialsStore, TIINGO_KEY, TWELVEDATA_KEY,
    };
    use degenview_market::ports::credentials::{AlpacaAuth, Credentials};
    use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};

    struct Stores {
        alpaca: AlpacaCredentialsStore,
        alpaca_sign_in: AlpacaSignInStore,
        oanda: OandaCredentialsStore,
        cmc: ApiKeyStore,
        tiingo: ApiKeyStore,
        bitpanda: ApiKeyStore,
        twelvedata: ApiKeyStore,
    }

    /// Stores in memory, none shared with the app's.
    fn stores() -> Stores {
        Stores {
            alpaca: AlpacaCredentialsStore::with_backend(Box::new(MemoryBackend::default())),
            alpaca_sign_in: AlpacaSignInStore::with_backend(Box::new(MemoryBackend::default())),
            oanda: OandaCredentialsStore::with_backend(Box::new(MemoryBackend::default())),
            cmc: ApiKeyStore::with_backend(CMC_KEY, Box::new(MemoryBackend::default())),
            tiingo: ApiKeyStore::with_backend(TIINGO_KEY, Box::new(MemoryBackend::default())),
            bitpanda: ApiKeyStore::with_backend(BITPANDA_KEY, Box::new(MemoryBackend::default())),
            twelvedata: ApiKeyStore::with_backend(
                TWELVEDATA_KEY,
                Box::new(MemoryBackend::default()),
            ),
        }
    }

    fn over(stores: &Stores, env: fn(&str) -> Option<String>) -> KeychainCredentials<'_> {
        KeychainCredentials::over(
            &stores.alpaca,
            &stores.alpaca_sign_in,
            &stores.oanda,
            super::super::credentials::KeyStores {
                cmc: &stores.cmc,
                tiingo: &stores.tiingo,
                bitpanda: &stores.bitpanda,
                twelvedata: &stores.twelvedata,
            },
            env,
        )
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn each_venue_is_given_the_login_saved_for_it() {
        let stores = stores();
        stores
            .alpaca
            .save(&AlpacaCredentials {
                key_id: "alpaca-id".to_owned(),
                secret_key: "alpaca-secret".to_owned(),
            })
            .unwrap();
        stores
            .oanda
            .save(&OandaCredentials {
                account_id: "101-001".to_owned(),
                access_token: "oanda-token".to_owned(),
                environment: OandaEnvironment::Practice,
            })
            .unwrap();
        stores.cmc.save("cmc-key").unwrap();
        stores.tiingo.save("tiingo-token").unwrap();
        let credentials = over(&stores, no_env);
        assert_eq!(credentials.tiingo().as_deref(), Some("tiingo-token"));
        assert_eq!(
            credentials.alpaca(),
            Some(AlpacaAuth::keys("alpaca-id", "alpaca-secret"))
        );
        assert_eq!(
            credentials.oanda(),
            Some(OandaCredentials {
                account_id: "101-001".to_owned(),
                access_token: "oanda-token".to_owned(),
                environment: OandaEnvironment::Practice,
            })
        );
        assert_eq!(credentials.cmc().as_deref(), Some("cmc-key"));
    }

    #[test]
    fn alpaca_is_signed_with_the_sign_in_while_there_is_one_and_the_keys_after_it() {
        let stores = stores();
        stores
            .alpaca
            .save(&AlpacaCredentials {
                key_id: "alpaca-id".to_owned(),
                secret_key: "alpaca-secret".to_owned(),
            })
            .unwrap();
        stores
            .alpaca_sign_in
            .save(&AlpacaSignIn {
                access_token: "alpaca-token".to_owned(),
                scope: "data".to_owned(),
            })
            .unwrap();
        let credentials = over(&stores, no_env);
        assert_eq!(
            credentials.alpaca(),
            Some(AlpacaAuth::token("alpaca-token"))
        );
        stores
            .alpaca_sign_in
            .save(&AlpacaSignIn::default())
            .unwrap();
        assert_eq!(
            credentials.alpaca(),
            Some(AlpacaAuth::keys("alpaca-id", "alpaca-secret")),
            "the keys were kept"
        );
    }

    #[test]
    fn a_venue_with_nothing_saved_is_not_given_another_ones_login() {
        let stores = stores();
        stores.cmc.save("cmc-key").unwrap();
        let credentials = over(&stores, no_env);
        assert_eq!(credentials.alpaca(), None);
        assert_eq!(credentials.oanda(), None);
        assert_eq!(credentials.cmc().as_deref(), Some("cmc-key"));
    }

    #[test]
    fn without_a_saved_login_each_venue_reads_its_own_environment_variables() {
        fn env(name: &str) -> Option<String> {
            Some(
                match name {
                    "DEGENVIEW_ALPACA_KEY_ID" => "env-alpaca-id",
                    "DEGENVIEW_ALPACA_SECRET_KEY" => "env-alpaca-secret",
                    "DEGENVIEW_OANDA_ACCOUNT_ID" => "env-account",
                    "DEGENVIEW_OANDA_ACCESS_TOKEN" => "env-token",
                    "DEGENVIEW_CMC_API_KEY" => "env-cmc",
                    _ => return None,
                }
                .to_owned(),
            )
        }
        let stores = stores();
        let credentials = over(&stores, env);
        assert_eq!(
            credentials.alpaca(),
            Some(AlpacaAuth::keys("env-alpaca-id", "env-alpaca-secret"))
        );
        let oanda = credentials.oanda().expect("a login");
        assert_eq!(
            (oanda.account_id.as_str(), oanda.access_token.as_str()),
            ("env-account", "env-token")
        );
        assert_eq!(credentials.cmc().as_deref(), Some("env-cmc"));
    }

    #[test]
    fn alpaca_is_configured_by_the_stores_and_environment_it_is_signed_from() {
        fn env(name: &str) -> Option<String> {
            name.starts_with("DEGENVIEW_ALPACA_")
                .then(|| "from-env".to_owned())
        }
        let stores = stores();
        assert!(!over(&stores, no_env).alpaca_configured());
        assert!(over(&stores, env).alpaca_configured());
        stores
            .alpaca_sign_in
            .save(&AlpacaSignIn {
                access_token: "alpaca-token".to_owned(),
                scope: "data".to_owned(),
            })
            .unwrap();
        assert!(over(&stores, no_env).alpaca_configured());
    }
}
