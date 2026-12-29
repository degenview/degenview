//! Oanda's prices for a watchlist. `/accounts/{id}/pricing` answers the mid of the inside bid and
//! ask of every instrument asked for, plus the price about a day ago so the change column has a
//! basis. The day-ago prices are read from memory only; the ones it lacks are refreshed in the
//! background (`Outcome::background`), so one slow candle request cannot stall the quote round for
//! every provider.

use super::Oanda;
use super::wire::{Api, MARKET_STATUSES, api_request};
use crate::candles::normalize;
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::candles::{CandleRequest, Span};
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{Kline, Timeframe, VenueSymbol};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The prices a day ago that quotes are measured against, kept between rounds.
#[derive(Default)]
pub(super) struct DayAgo {
    /// Oanda's pricing answer carries no 24h figure; one hourly candle per instrument supplies it.
    references: Arc<Mutex<DayAgoReferences>>,
    /// Set while a background refresh of those prices is pending or running, so rounds do not
    /// stack them.
    refreshing: Arc<AtomicBool>,
}

/// The claim on the refresh of the prices a day ago, held by the job that does it. Dropping the
/// job, run or not (a lane that was shut, a panic in a request), gives the claim back, so the
/// next round can ask again.
struct Refreshing(Arc<AtomicBool>);

impl Refreshing {
    /// The claim, unless a refresh holds it.
    fn claim(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| Self(Arc::clone(flag)))
    }
}

impl Drop for Refreshing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl QuoteSource for Oanda {
    fn batch_size(&self, _: Market) -> usize {
        100
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let login = self.login()?;
        let symbols = requests
            .iter()
            .map(|request| request.symbol.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let request = api_request(
            &login,
            &format!(
                "/accounts/{}/pricing?instruments={symbols}",
                login.account_id
            ),
        );
        // The caller owns backoff: a refused round is not asked again.
        let body = self.api.send(&request, MARKET_STATUSES, Retry::Never)?;
        let mut quotes = parse(&body, requests)?;
        let now = self.clock.now_ms();
        let environment = login.environment;
        let stale = {
            let references = lock(&self.day_ago.references);
            references.fill(environment, &mut quotes, requests, now);
            references.stale(environment, requests, now)
        };
        let background = if stale.is_empty() {
            None
        } else {
            Refreshing::claim(&self.day_ago.refreshing).map(|claim| {
                let references = Arc::clone(&self.day_ago.references);
                let api = self.api.clone();
                Background::new(move || {
                    let _claim = claim;
                    for instrument in stale {
                        if let Ok(reference) = day_ago_price(&api, &login, &instrument, now) {
                            lock(&references).insert(environment, instrument, reference);
                        }
                    }
                })
            })
        };
        Ok(Fetched {
            outcome: Outcome::from_quotes(quotes),
            background,
        })
    }
}

/// `{"prices": [{"instrument": "EUR_USD", "bids": [{"price": "1.08501"}], "asks": [{"price":
/// "1.08521"}], "time": ISO}]}`: the quote of a market is the mid of its inside bid and ask.
/// A market that is not tradeable right now has empty level arrays, so the closeout prices
/// are the fallback.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Oanda, body)?;
    let prices = value
        .get("prices")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Oanda, "expected a price list"))?;
    let mut quotes = HashMap::new();
    for request in requests {
        let Some(price) = prices.iter().find(|price| {
            price
                .get("instrument")
                .and_then(Value::as_str)
                .is_some_and(|name| name.eq_ignore_ascii_case(request.symbol.as_str()))
        }) else {
            continue;
        };
        let bid = number(price.pointer("/bids/0/price"))
            .or_else(|| number(price.pointer("/closeoutBid")));
        let ask = number(price.pointer("/asks/0/price"))
            .or_else(|| number(price.pointer("/closeoutAsk")));
        let mid = match (bid, ask) {
            (Some(bid), Some(ask)) => (bid + ask) / 2.0,
            _ => continue,
        };
        if mid > 0.0 {
            quotes.insert(
                request.symbol.as_str().to_owned(),
                SourceQuote {
                    price: mid,
                    previous_day_price: None,
                    bid: None,
                    ask: None,
                    volume_24h: None,
                    volume_kind: None,
                    timestamp_ms: price
                        .pointer("/time")
                        .and_then(Value::as_str)
                        .and_then(degenview_market_core::calendar::parse_iso8601),
                    extended: None,
                    market_closed: false,
                    trade_time_unknown: false,
                    own: Vec::new(),
                },
            );
        }
    }
    Ok(quotes)
}

const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Copy)]
struct DayAgoReference {
    hour: i64,
    price: Option<f64>,
}

fn day_ago_hour(now: i64) -> i64 {
    (now - 24 * HOUR_MS).div_euclid(HOUR_MS) * HOUR_MS
}

/// Each Oanda instrument's reference for a given cutoff hour, apart by environment: a practice
/// quote is never measured against a live candle, nor the other way round.
#[derive(Default)]
struct DayAgoReferences(HashMap<(OandaEnvironment, VenueSymbol), DayAgoReference>);

impl DayAgoReferences {
    fn current(
        &self,
        environment: OandaEnvironment,
        instrument: &VenueSymbol,
        now: i64,
    ) -> Option<DayAgoReference> {
        self.0
            .get(&(environment, instrument.clone()))
            .copied()
            .filter(|reference| reference.hour == day_ago_hour(now))
    }

    /// Attach references already obtained for the current cutoff hour.
    fn fill(
        &self,
        environment: OandaEnvironment,
        quotes: &mut HashMap<String, SourceQuote>,
        requests: &[QuoteRequest],
        now: i64,
    ) {
        for request in requests {
            if let Some(quote) = quotes.get_mut(request.symbol.as_str())
                && let Some(reference) = self.current(environment, &request.symbol, now)
            {
                quote.previous_day_price = reference.price;
            }
        }
    }

    /// The instruments that have no reference for the current cutoff hour.
    fn stale(
        &self,
        environment: OandaEnvironment,
        requests: &[QuoteRequest],
        now: i64,
    ) -> Vec<VenueSymbol> {
        requests
            .iter()
            .map(|request| request.symbol.clone())
            .filter(|instrument| self.current(environment, instrument, now).is_none())
            .collect()
    }

    fn insert(
        &mut self,
        environment: OandaEnvironment,
        instrument: VenueSymbol,
        reference: DayAgoReference,
    ) {
        self.0.insert((environment, instrument), reference);
    }
}

/// The opening midpoint of the candle covering 24 hours ago. A closed market
/// has no reference for that hour.
fn day_ago_price(
    api: &Api,
    login: &OandaCredentials,
    instrument: &VenueSymbol,
    now: i64,
) -> Result<DayAgoReference, ProviderError> {
    day_ago_reference(now, |start, end| {
        api.candles(
            login,
            now,
            &CandleRequest {
                symbol: instrument,
                timeframe: Timeframe::HOUR_1,
                span: Span::Between {
                    start_ms: start,
                    end_ms: end,
                    max: 1,
                },
            },
        )
        .map(normalize)
    })
}

fn day_ago_reference(
    now: i64,
    fetch: impl FnOnce(i64, i64) -> Result<Vec<Kline>, ProviderError>,
) -> Result<DayAgoReference, ProviderError> {
    let hour = day_ago_hour(now);
    let price = fetch(hour, hour + HOUR_MS)?
        .into_iter()
        .find(|candle| candle.open_time == hour)
        .map(|candle| candle.open);
    Ok(DayAgoReference { hour, price })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ErrorKind, Scope};
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;

    #[test]
    fn quotes_are_the_mid_of_the_inside_bid_and_ask() {
        // Oanda answers with arrays of price levels; the first of each is the inside market.
        let body = r#"{
            "prices":[
                {"instrument":"EUR_USD","bids":[{"price":"1.08501","liquidity":10000000}],"asks":[{"price":"1.08521","liquidity":10000000}],"status":"tradeable","time":"2026-10-09T13:00:00Z"},
                {"instrument":"XAU_USD","bids":[{"price":"2650.10"}],"asks":[{"price":"2650.30"}],"status":"tradeable","time":"2026-10-09T13:00:00Z"},
                {"instrument":"HALTED","bids":[],"asks":[],"closeoutBid":"1.10000","closeoutAsk":"1.10020","status":"halted","time":"2026-10-09T13:00:00Z"},
                {"instrument":"NOLEVELS","status":"halted"}
            ]
        }"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "eur_usd"),
                QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "XAU_USD"),
                QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "HALTED"),
                QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "NOLEVELS"),
                QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "ABSENT"),
            ],
        )
        .unwrap();
        assert_eq!(quotes.len(), 3);
        assert_eq!(quotes["EUR_USD"].price, 1.08511);
        assert_eq!(
            quotes["EUR_USD"].timestamp_ms,
            Some(
                degenview_market_core::calendar::days_from_civil(2026, 10, 9) * 86_400_000
                    + 13 * 3_600_000
            )
        );
        assert_eq!(quotes["XAU_USD"].price, 2650.2);
        // A halted market still has a price, from its closeout levels.
        assert_eq!(quotes["HALTED"].price, 1.10010);
        assert!(
            parse(
                "not json",
                &[QuoteRequest::plain(
                    degenview_market_core::DataSource::Oanda,
                    "EUR_USD"
                )]
            )
            .is_err()
        );
        assert_eq!(
            parse(
                r#"{"errorMessage":"bad"}"#,
                &[QuoteRequest::plain(
                    degenview_market_core::DataSource::Oanda,
                    "EUR_USD"
                )]
            )
            .expect_err("no prices"),
            ProviderError::malformed(DataSource::Oanda, "expected a price list")
        );
    }

    #[test]
    fn the_day_ago_reference_requests_the_hour_covering_the_cutoff() {
        let hour = degenview_market_core::calendar::parse_iso8601("2026-11-25T17:00:00Z").unwrap();
        let now = hour + 24 * HOUR_MS + 123_456;
        let reference = day_ago_reference(now, |start, end| {
            assert_eq!((start, end), (hour, hour + HOUR_MS));
            Ok(vec![Kline {
                open_time: start,
                close_time: end - 1,
                open: 5100.0,
                high: 5110.0,
                low: 5090.0,
                close: 5105.0,
                volume: 1.0,
            }])
        })
        .unwrap();
        assert_eq!(reference.price, Some(5100.0));
    }

    #[test]
    fn a_closed_hour_has_no_reference_and_is_not_fetched_again() {
        let now = degenview_market_core::calendar::parse_iso8601("2026-11-29T23:00:00Z").unwrap();
        let reference = day_ago_reference(now, |_, _| Ok(Vec::new())).unwrap();
        assert_eq!(reference.price, None);
        let mut references = DayAgoReferences::default();
        references.insert(
            OandaEnvironment::Live,
            VenueSymbol::new(DataSource::Oanda, "EUR_USD"),
            reference,
        );
        assert!(
            references
                .stale(
                    OandaEnvironment::Live,
                    &[QuoteRequest::plain(
                        degenview_market_core::DataSource::Oanda,
                        "EUR_USD"
                    )],
                    now + 1
                )
                .is_empty()
        );
    }

    fn instruments(symbols: Vec<VenueSymbol>) -> Vec<String> {
        symbols
            .iter()
            .map(|symbol| symbol.as_str().to_owned())
            .collect()
    }

    fn quote(price: f64) -> SourceQuote {
        SourceQuote {
            price,
            previous_day_price: None,
            bid: None,
            ask: None,
            volume_24h: None,
            volume_kind: None,
            timestamp_ms: None,
            extended: None,
            market_closed: false,
            trade_time_unknown: false,
            own: Vec::new(),
        }
    }

    #[test]
    fn the_publication_path_reads_only_the_cache_and_the_rest_is_stale() {
        let requests = vec![
            QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "EUR_USD"),
            QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "SPX500_USD"),
            QuoteRequest::plain(degenview_market_core::DataSource::Oanda, "NOQUOTE"),
        ];
        let mut quotes: HashMap<String, SourceQuote> = requests
            .iter()
            .map(|request| (request.symbol.as_str().to_owned(), quote(1.0)))
            .collect();
        let now = 25 * HOUR_MS - 1;
        let live = OandaEnvironment::Live;
        let mut references = DayAgoReferences::default();
        references.insert(
            live,
            VenueSymbol::new(DataSource::Oanda, "EUR_USD"),
            DayAgoReference {
                hour: day_ago_hour(now),
                price: Some(1.05),
            },
        );
        references.fill(live, &mut quotes, &requests, now);
        assert_eq!(quotes["EUR_USD"].previous_day_price, Some(1.05));
        assert_eq!(
            quotes["SPX500_USD"].previous_day_price, None,
            "no network read on the publication path"
        );
        assert_eq!(
            instruments(references.stale(live, &requests, now)),
            ["SPX500_USD", "NOQUOTE"],
            "the instruments to refresh in the background"
        );
        // Once the entry ages out it is stale too, and a fresh quote is left without a change.
        let aged = now + 1;
        assert_eq!(
            instruments(references.stale(live, &requests, aged)),
            ["EUR_USD", "SPX500_USD", "NOQUOTE"]
        );
        let mut fresh: HashMap<String, SourceQuote> =
            HashMap::from([("EUR_USD".to_owned(), quote(1.1))]);
        references.fill(live, &mut fresh, &requests, aged);
        assert_eq!(fresh["EUR_USD"].previous_day_price, None);
    }

    #[test]
    fn a_reference_serves_only_the_environment_it_was_read_from() {
        let now = 25 * HOUR_MS;
        let requests = vec![QuoteRequest::plain(
            degenview_market_core::DataSource::Oanda,
            "EUR_USD",
        )];
        let mut references = DayAgoReferences::default();
        references.insert(
            OandaEnvironment::Live,
            VenueSymbol::new(DataSource::Oanda, "EUR_USD"),
            DayAgoReference {
                hour: day_ago_hour(now),
                price: Some(1.05),
            },
        );
        let mut quotes = HashMap::from([(requests[0].symbol.as_str().to_owned(), quote(1.1))]);
        references.fill(OandaEnvironment::Practice, &mut quotes, &requests, now);
        assert_eq!(quotes["EUR_USD"].previous_day_price, None);
        assert_eq!(
            instruments(references.stale(OandaEnvironment::Practice, &requests, now)),
            ["EUR_USD"]
        );
    }

    fn login() -> OandaCredentials {
        OandaCredentials {
            account_id: "101-001".into(),
            access_token: "tok".into(),
            environment: OandaEnvironment::Practice,
        }
    }

    const PRICING: &str = r#"{"prices":[{"instrument":"EUR_USD","bids":[{"price":"1.0850"}],"asks":[{"price":"1.0852"}],"time":"2026-11-16T12:00:00Z"}]}"#;

    fn fetch(oanda: &Oanda) -> Result<Fetched, ProviderError> {
        oanda.fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(
                degenview_market_core::DataSource::Oanda,
                "EUR_USD",
            )],
        )
    }

    #[test]
    fn a_round_is_one_signed_pricing_request_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.credentials.save_oanda(login());
        rig.http.on("/pricing", PRICING);
        let fetched = fetch(&Oanda::new(&rig.context())).expect("priced");
        assert_eq!(fetched.outcome.quotes["EUR_USD"].price, 1.0851);
        assert_eq!(
            rig.http.sent()[0],
            Sent {
                url: "https://api-fxpractice.oanda.com/v3/accounts/101-001/pricing?instruments=EUR_USD"
                    .to_owned(),
                headers: vec![("Authorization".to_owned(), "Bearer tok".to_owned())],
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None, body: None,
}
        );
        assert_eq!(rig.credentials.oanda_lookups(), 1);
    }

    #[test]
    fn without_a_login_nothing_is_asked() {
        let rig = Rig::new();
        let failure = fetch(&Oanda::new(&rig.context())).unwrap_err();
        assert_eq!(failure.kind, ErrorKind::MissingKey);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_400_names_an_unknown_instrument_and_a_refused_token_is_the_sources() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.credentials.save_oanda(login());
            rig.http.fail("/pricing", Error::Status(status));
            fetch(&Oanda::new(&rig.context())).unwrap_err().kind
        };
        assert_eq!(kind(400).scope(), Scope::Symbol);
        assert_eq!(kind(401), ErrorKind::Unauthorized);
        assert_eq!(kind(403), ErrorKind::Unauthorized);
        assert_eq!(kind(429), ErrorKind::RateLimited);
    }

    #[test]
    fn a_price_a_day_ago_is_fetched_in_the_background_once_and_used_by_the_next_round() {
        let rig = Rig::new();
        // Tuesday noon: a day ago is Monday, not the closed Sunday.
        let day = std::time::Duration::from_secs(86_400);
        rig.clock.advance(day);
        rig.credentials.save_oanda(login());
        rig.http.on("/pricing", PRICING);
        rig.http.on("/pricing", PRICING);
        rig.http.on("/pricing", PRICING);
        let oanda = Oanda::new(&rig.context());

        let mut first = fetch(&oanda).expect("priced");
        assert_eq!(first.outcome.quotes["EUR_USD"].previous_day_price, None);
        assert!(first.background.is_some());
        // Another round before the refresh has run does not stack a second one.
        let second = fetch(&oanda).expect("priced");
        assert!(second.background.is_none());

        let cutoff = day_ago_hour(Rig::NOON + day.as_millis() as i64);
        rig.http.on(
            "/instruments/EUR_USD/candles?",
            &format!(
                r#"{{"candles":[{{"time":"{}","volume":1,"complete":true,"mid":{{"o":"1.05","h":"1.06","l":"1.04","c":"1.05"}}}}]}}"#,
                degenview_market_core::calendar::iso8601(cutoff)
            ),
        );
        first.background.take().expect("a refresh").run();
        assert!(rig.http.urls().iter().any(|url| url.contains("/candles?")));

        let third = fetch(&oanda).expect("priced");
        assert_eq!(
            third.outcome.quotes["EUR_USD"].previous_day_price,
            Some(1.05)
        );
        assert!(third.background.is_none(), "nothing is stale any more");
    }

    #[test]
    fn a_refresh_that_never_runs_gives_its_claim_back() {
        let rig = Rig::new();
        rig.credentials.save_oanda(login());
        for _ in 0..3 {
            rig.http.on("/pricing", PRICING);
        }
        let oanda = Oanda::new(&rig.context());

        let dropped = fetch(&oanda).expect("priced").background;
        assert!(dropped.is_some());
        assert!(
            fetch(&oanda).expect("priced").background.is_none(),
            "held while the job is pending"
        );
        drop(dropped);
        assert!(
            fetch(&oanda).expect("priced").background.is_some(),
            "a job dropped unrun releases the claim"
        );
    }

    #[test]
    fn a_refresh_that_panics_gives_its_claim_back() {
        let flag = Arc::new(AtomicBool::new(false));
        let claim = Refreshing::claim(&flag).expect("free");
        assert!(Refreshing::claim(&flag).is_none(), "held");
        let job = Background::new(move || {
            let _claim = claim;
            panic!("a request panicked");
        });
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run())).is_err());
        assert!(Refreshing::claim(&flag).is_some(), "released by the unwind");
    }
}
