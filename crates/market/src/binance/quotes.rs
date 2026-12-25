//! Binance's prices for a watchlist: the 24-hour ticker of a market. Spot takes a list of names
//! and answers those; the futures API takes one name, or none and answers every market.

use super::{Binance, MARKET_STATUSES, RATE_STATUSES, endpoints, pace};
use crate::error::{ProviderError, Scope, Statuses};
use crate::ports::http::{Request, Retry};
use crate::url::encode_component;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, json, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use degenview_market_core::{DataSource, Listing, VenueSymbol};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl QuoteSource for Binance {
    fn batch_size(&self, market: Market) -> usize {
        // Without a batch size one call answers every market of the listing.
        endpoints(market).ticker_batch.unwrap_or(usize::MAX)
    }

    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        // Open interest is no ticker's: each series is read from its own history.
        let (series, requests): (Vec<_>, Vec<_>) = requests
            .iter()
            .cloned()
            .partition(|request| !DataSource::Binance.streams_symbol(request.symbol.as_str()));
        let open_interest = crate::open_interest::quotes(self, self.clock.now_ms(), &series);
        let mut fetched = if requests.is_empty() {
            Fetched::from(Outcome {
                complete: open_interest.complete,
                ..Outcome::default()
            })
        } else {
            self.tickers_of(market, &requests)?
        };
        fetched.outcome.quotes.extend(open_interest.quotes);
        fetched.outcome.rejected.extend(open_interest.rejected);
        fetched.outcome.failed.extend(open_interest.failed);
        Ok(fetched)
    }
}

impl Binance {
    fn tickers_of(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let listing = Listing::new(DataSource::Binance, market);
        let url = url(market, requests);
        // The caller owns backoff: a refused round is not asked again.
        let request = Request::get(&url)
            .retry(Retry::Never)
            .statuses(statuses(market, requests))
            .paced(pace(listing, ticker_weight(market, requests.len())));
        match self.http.fetch(listing, &request) {
            Ok(body) => outcome(market, &body, requests),
            Err(failure) => refusal(market, requests, failure),
        }
        .map(Fetched::from)
    }
}

/// What the statuses of a quote request mean. A 400 from a request that names the markets it asks
/// for says one of them is unknown (the engine then looks for it); from one that names none (the
/// futures API's whole ticker list) it says nothing about any, and backs the source off. Spot
/// names its markets; the futures API only does for one.
fn statuses(market: Market, requests: &[QuoteRequest]) -> Statuses {
    if endpoints(market).ticker_batch.is_some() || requests.len() == 1 {
        MARKET_STATUSES
    } else {
        RATE_STATUSES
    }
}

/// What Binance charges for a 24-hour ticker of `count` markets: spot by how many it names, the
/// futures API one by name or all of them.
fn ticker_weight(market: Market, count: usize) -> u16 {
    match (endpoints(market).ticker_batch, count) {
        (None, 1) => 1,
        (None, _) => 40,
        (Some(_), 0..=20) => 2,
        (Some(_), 21..=100) => 40,
        (Some(_), _) => 80,
    }
}

/// The 24-hour ticker URL of `market` for `requests`. Spot takes a list: `symbols` is a JSON
/// array, so its brackets and quotes are percent-encoded: sent raw they are not valid in a URL,
/// the HTTP client refuses the request, and every Binance quote in every watchlist stays empty.
/// The futures API ignores a list: one market is asked for by name, more as the whole exchange.
fn url(market: Market, requests: &[QuoteRequest]) -> String {
    let endpoints = endpoints(market);
    if endpoints.ticker_batch.is_none() {
        return match requests {
            [one] => format!(
                "{}?symbol={}",
                endpoints.ticker_url,
                encode_component(pair(&one.symbol))
            ),
            _ => endpoints.ticker_url.to_owned(),
        };
    }
    let list = requests
        .iter()
        .map(|request| format!("%22{}%22", encode_component(pair(&request.symbol))))
        .collect::<Vec<_>>()
        .join("%2C");
    format!("{}?symbols=%5B{list}%5D&type=MINI", endpoints.ticker_url)
}

/// The pair a market of the app names, as Binance's answers write it.
fn pair(symbol: &VenueSymbol) -> &str {
    split_market(symbol.as_str()).0
}

/// What a failed request says. A futures market asked for by name and refused is one the exchange
/// never listed; a refused spot batch is left to be halved.
fn refusal(
    market: Market,
    requests: &[QuoteRequest],
    failure: ProviderError,
) -> Result<Outcome, ProviderError> {
    match (failure, requests) {
        (failure, [one])
            if failure.kind.scope() == Scope::Symbol
                && endpoints(market).ticker_batch.is_none() =>
        {
            Ok(Outcome {
                rejected: HashSet::from([one.symbol.as_str().to_owned()]),
                complete: true,
                ..Outcome::default()
            })
        }
        (failure, _) => Err(failure),
    }
}

/// The quotes of an answer. A futures answer also says which of the asked markets do not exist,
/// those it lacks: a spot request for an unknown one is refused instead, and found by halving.
fn outcome(
    market: Market,
    body: &str,
    requests: &[QuoteRequest],
) -> Result<Outcome, ProviderError> {
    let mut outcome = Outcome::from_quotes(parse(market, body, requests)?);
    if endpoints(market).ticker_batch.is_none() {
        let answer = json(Listing::new(DataSource::Binance, market), body)?;
        let listed: HashSet<String> = tickers(&answer)
            .into_iter()
            .flatten()
            .filter_map(|ticker| Some(ticker.get("symbol")?.as_str()?.to_uppercase()))
            .collect();
        outcome.rejected = requests
            .iter()
            .filter(|request| !listed.contains(pair(&request.symbol)))
            .map(|request| request.symbol.as_str().to_owned())
            .collect();
        outcome.complete = true;
    }
    Ok(outcome)
}

/// The tickers of a `/ticker/24hr` answer: a list, or the one object of a market asked for alone.
/// A futures market asked for alone that no longer trades is answered with an empty object. An
/// empty list says nothing about any market, so it is no answer.
fn tickers(answer: &Value) -> Option<&[Value]> {
    match answer {
        Value::Array(tickers) if !tickers.is_empty() => Some(tickers),
        Value::Object(ticker) if ticker.is_empty() => Some(&[]),
        Value::Object(ticker) if ticker.contains_key("symbol") => {
            Some(std::slice::from_ref(answer))
        }
        _ => None,
    }
}

/// `/ticker/24hr?type=MINI`: `openPrice` is the rolling 24h open, a truer day-change
/// reference than a candle picked from the last 25 hours.
fn parse(
    market: Market,
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let listing = Listing::new(DataSource::Binance, market);
    let value = json(listing, body)?;
    let tickers: HashMap<String, &Value> = tickers(&value)
        .ok_or_else(|| ProviderError::malformed(listing, "expected a ticker list"))?
        .iter()
        .filter_map(|ticker| Some((ticker.get("symbol")?.as_str()?.to_uppercase(), ticker)))
        .collect();
    let mut quotes = HashMap::new();
    for request in requests {
        let symbol = pair(&request.symbol);
        let Some(ticker) = tickers.get(symbol) else {
            continue;
        };
        let Some(price) = number(ticker.get("lastPrice")).filter(|price| *price > 0.0) else {
            continue;
        };
        let mut quote = SourceQuote {
            price,
            previous_day_price: number(ticker.get("openPrice")),
            timestamp_ms: ticker.get("closeTime").and_then(Value::as_i64),
            ..SourceQuote::default()
        };
        // Turnover is only a dollar figure on a dollar-quoted pair; otherwise report units traded.
        let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| symbol.ends_with(quote));
        if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("quoteVolume"))) {
            quote.volume_24h = Some(turnover);
            quote.volume_kind = Some(VolumeKind::QuoteCurrency);
        } else if let Some(units) = number(ticker.get("volume")) {
            quote.volume_24h = Some(units);
            quote.volume_kind = Some(VolumeKind::Base);
        }
        quotes.insert(request.symbol.as_str().to_owned(), quote);
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use crate::venue::quotes::Outcome;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest::plain(DataSource::Binance, symbol)
    }

    #[test]
    fn one_futures_market_is_asked_by_name_and_more_as_the_whole_list() {
        let ask = request;
        assert_eq!(
            url(Market::Perpetual, &[ask("BTCUSDT.P")]),
            "https://fapi.binance.com/fapi/v1/ticker/24hr?symbol=BTCUSDT"
        );
        assert_eq!(
            url(Market::Perpetual, &[ask("BTCUSDT.P"), ask("ETHUSDT.P")]),
            "https://fapi.binance.com/fapi/v1/ticker/24hr"
        );
        let one = r#"{"symbol":"BTCUSDT","lastPrice":"2","openPrice":"1","quoteVolume":"5"}"#;
        let outcome = outcome(Market::Perpetual, one, &[ask("BTCUSDT.P")]).expect("parsed");
        assert_eq!(outcome.quotes["BTCUSDT.P"].price, 2.0);
        assert!(outcome.rejected.is_empty());
        let body = r#"[{"symbol":"BTCUSDT","lastPrice":"2","openPrice":"1","quoteVolume":"5"}]"#;
        let quotes = parse(Market::Perpetual, body, &[ask("BTCUSDT.P")]).expect("parsed");
        assert_eq!(quotes["BTCUSDT.P"].price, 2.0);
        assert_eq!(quotes["BTCUSDT.P"].volume_24h, Some(5.0), "dollar quoted");
    }

    #[test]
    fn mini_ticker_with_dollar_and_base_volume() {
        let body = r#"[
            {"symbol":"BTCUSDT","lastPrice":"67000.5","openPrice":"66000","volume":"100","quoteVolume":"6700000","closeTime":1700000000000},
            {"symbol":"ETHBTC","lastPrice":"0.05","openPrice":"0.049","volume":"2000","quoteVolume":"100","closeTime":1700000000001}
        ]"#;
        let quotes = parse(
            Market::Spot,
            body,
            &[request("BTCUSDT"), request("ETHBTC"), request("GONEUSDT")],
        )
        .unwrap();
        assert_eq!(quotes.len(), 2, "an unanswered symbol is omitted");
        let btc = &quotes["BTCUSDT"];
        assert_eq!(
            (btc.price, btc.previous_day_price),
            (67_000.5, Some(66_000.0))
        );
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(6_700_000.0), Some(VolumeKind::QuoteCurrency))
        );
        assert_eq!(btc.timestamp_ms, Some(1_700_000_000_000));
        let eth = &quotes["ETHBTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base)),
            "no dollar figure on a non-dollar pair"
        );
    }

    #[test]
    fn the_binance_url_encodes_its_symbol_list() {
        let url = url(Market::Spot, &[request("btcusdt"), request("ETHUSDT")]);
        assert_eq!(
            url,
            "https://api.binance.com/api/v3/ticker/24hr?symbols=%5B%22BTCUSDT%22%2C%22ETHUSDT%22%5D&type=MINI"
        );
        assert!(!url.contains(['[', ']', '"']), "only URL-safe characters");
    }

    #[test]
    fn an_unreadable_binance_answer_names_the_list_that_was_asked() {
        for (market, listing) in [
            (Market::Spot, Listing::spot(DataSource::Binance)),
            (Market::Perpetual, Listing::BINANCE_PERPETUAL),
        ] {
            for body in ["not json", r#"{"code":-1121}"#] {
                let asked = [request("BTCUSDT")];
                assert_eq!(
                    parse(market, body, &asked).unwrap_err().venue,
                    listing,
                    "{market:?} {body}"
                );
                assert_eq!(
                    outcome(market, body, &asked).unwrap_err().venue,
                    listing,
                    "{market:?} {body}"
                );
            }
        }
    }

    #[test]
    fn rejects_non_arrays_and_zero_prices() {
        assert!(matches!(
            parse(Market::Spot, r#"{"code":-1121}"#, &[request("X")]),
            Err(ProviderError {
                kind: ErrorKind::Malformed(_),
                ..
            })
        ));
        let zero = r#"[{"symbol":"AUSDT","lastPrice":"0","openPrice":"1"}]"#;
        assert!(
            parse(Market::Spot, zero, &[request("AUSDT")])
                .unwrap()
                .is_empty()
        );
    }

    const LIST: &str =
        r#"[{"symbol":"BTCUSDT","lastPrice":"2","openPrice":"1","quoteVolume":"5"}]"#;

    fn fetch(rig: &Rig, market: Market, symbols: &[&str]) -> Result<Outcome, ProviderError> {
        let requests: Vec<QuoteRequest> = symbols.iter().map(|s| request(s)).collect();
        Binance::new(&rig.context())
            .fetch_quotes(market, &requests)
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_request_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("api.binance.com", LIST);
        let outcome = fetch(&rig, Market::Spot, &["BTCUSDT"]).expect("priced");
        assert_eq!(outcome.quotes["BTCUSDT"].price, 2.0);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.binance.com/api/v3/ticker/24hr?symbols=%5B%22BTCUSDT%22%5D&type=MINI"
                    .to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: Some(crate::ports::http::Pace::Binance {
                    futures: false,
                    weight: 2
                }),
                body: None,
}]
        );
    }

    #[test]
    fn a_400_is_about_a_market_only_when_the_request_names_its_markets() {
        let scope = |market: Market, symbols: &[&str]| {
            let rig = Rig::new();
            rig.http.fail("binance.com", Error::Status(400));
            fetch(&rig, market, symbols).unwrap_err().kind.scope()
        };
        // Spot names its markets; the futures API only does for one.
        assert_eq!(scope(Market::Spot, &["AAA", "BBB"]), Scope::Symbol);
        assert_eq!(scope(Market::Perpetual, &["AAA.P", "BBB.P"]), Scope::Source);
    }

    #[test]
    fn a_futures_market_refused_by_name_is_one_the_exchange_never_listed() {
        let rig = Rig::new();
        rig.http.fail("fapi.binance.com", Error::Status(400));
        let outcome = fetch(&rig, Market::Perpetual, &["GONEUSDT.P"]).expect("settled");
        assert!(outcome.rejected.contains("GONEUSDT.P"));
        assert!(outcome.complete);
    }

    #[test]
    fn every_other_status_is_about_the_request_the_key_the_region_or_the_endpoint() {
        for status in [401, 403, 404, 418, 451] {
            let rig = Rig::new();
            rig.http.fail("binance.com", Error::Status(status));
            let failure = fetch(&rig, Market::Spot, &["AAA", "BBB"]).unwrap_err();
            assert_eq!(failure.kind.scope(), Scope::Source, "{status}");
        }
        let rig = Rig::new();
        rig.http.fail("binance.com", Error::Status(429));
        let failure = fetch(&rig, Market::Spot, &["AAA", "BBB"]).unwrap_err();
        assert_eq!(failure.kind, ErrorKind::RateLimited);
    }
}
