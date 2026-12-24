//! Bybit's prices for a watchlist. `/market/tickers?category=spot` (or `linear`, `inverse`)
//! answers every market of a category in one request, and the requested ones are kept; those a list
//! lacks do not exist. Perpetuals of both categories take a request each.

use super::wire::{Category, STATUSES, listing, result_of};
use super::{BASE_URL, Bybit};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl QuoteSource for Bybit {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every market of a category, so a round is one request a category however
        // many rows.
        2_000
    }

    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        // Open interest is no ticker's: each series is read from its own history.
        let (series, requests): (Vec<_>, Vec<_>) = requests
            .iter()
            .cloned()
            .partition(|request| !DataSource::Bybit.streams_symbol(request.symbol.as_str()));
        let open_interest = crate::open_interest::quotes(self, self.clock.now_ms(), &series);
        outcome.quotes.extend(open_interest.quotes);
        outcome.rejected.extend(open_interest.rejected);
        outcome.failed.extend(open_interest.failed);
        for &category in Category::all(market) {
            let asked: Vec<&QuoteRequest> = requests
                .iter()
                .filter(|request| {
                    Category::of(market, split_market(request.symbol.as_str()).0) == category
                })
                .collect();
            if asked.is_empty() {
                continue;
            }
            // The caller owns backoff: a refused round is not asked again.
            let url = format!("{BASE_URL}/tickers?category={}", category.name());
            let body = self.http.fetch(
                listing(market),
                &Request::get(&url).retry(Retry::Never).statuses(STATUSES),
            )?;
            let answered = parse(category, market, &body, &asked)?;
            outcome.quotes.extend(answered.quotes);
            outcome.rejected.extend(answered.rejected);
            outcome.complete &= answered.complete;
        }
        Ok(Fetched::from(outcome))
    }
}

/// One Bybit ticker (`/market/tickers` and the spot `tickers` topic carry the same fields): the
/// market and its price, with the change measured against the price 24 hours ago
/// (`prevPrice24h`) and the turnover (`turnover24h`, in the quote currency) as the volume of a
/// dollar-quoted pair, the units traded (`volume24h`) otherwise. An inverse contract has the two
/// the other way round: its `volume24h` is the dollars and its `turnover24h` the coin.
pub(super) fn ticker(category: Category, ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker.get("symbol")?.as_str()?.to_uppercase();
    let price = number(ticker.get("lastPrice")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(ticker.get("prevPrice24h")).filter(|open| *open > 0.0),
        ..SourceQuote::default()
    };
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    let dollars = match category {
        Category::Inverse => number(ticker.get("volume24h")),
        _ => number(ticker.get("turnover24h")).filter(|_| dollar_quoted),
    };
    if let Some(dollars) = dollars {
        quote.volume_24h = Some(dollars);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("volume24h")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

/// `/market/tickers`: every market of a category of `market` in one answer; the requested ones are
/// kept, and those a list that holds anything lacks are refused by name.
fn parse(
    category: Category,
    market: Market,
    body: &str,
    requests: &[&QuoteRequest],
) -> Result<Outcome, ProviderError> {
    let result = result_of(market, body)?;
    let rows = result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a ticker list"))?;
    let listed: HashSet<String> = rows
        .iter()
        .filter_map(|row| Some(row.get("symbol")?.as_str()?.to_uppercase()))
        .collect();
    let tickers: HashMap<String, SourceQuote> = rows
        .iter()
        .filter_map(|row| ticker(category, row))
        .collect();
    let mut outcome = Outcome {
        // An empty list says nothing about any market.
        complete: !listed.is_empty(),
        ..Outcome::default()
    };
    for request in requests {
        let symbol = request.symbol.as_str();
        let pair = split_market(symbol).0;
        if let Some(quote) = tickers.get(pair) {
            outcome.quotes.insert(symbol.to_owned(), quote.clone());
        } else if outcome.complete && !listed.contains(pair) {
            outcome.rejected.insert(symbol.to_owned());
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use degenview_market_core::DataSource;

    #[test]
    fn answers_every_spot_market_with_the_real_24h_reference() {
        let body = r#"{"retCode":0,"retMsg":"OK","result":{"category":"spot","list":[
            {"symbol":"BTCUSDT","lastPrice":"64298.1","prevPrice24h":"64675.6","volume24h":"12398.7","turnover24h":"801728667.2"},
            {"symbol":"ETHBTC","lastPrice":"0.05","prevPrice24h":"0.049","volume24h":"2000","turnover24h":"100"},
            {"symbol":"DEADUSDT","lastPrice":"0","prevPrice24h":"1","volume24h":"1","turnover24h":"1"}
        ]},"time":1}"#;
        let outcome = parse(
            Category::Spot,
            Market::Spot,
            body,
            &[
                &QuoteRequest::plain(degenview_market_core::DataSource::Bybit, "BTCUSDT"),
                &QuoteRequest::plain(degenview_market_core::DataSource::Bybit, "ETHBTC"),
                &QuoteRequest::plain(degenview_market_core::DataSource::Bybit, "DEADUSDT"),
                &QuoteRequest::plain(degenview_market_core::DataSource::Bybit, "MISSINGUSDT"),
            ],
        )
        .unwrap();
        assert!(outcome.complete);
        assert_eq!(
            outcome.rejected,
            HashSet::from(["MISSINGUSDT".to_owned()]),
            "only what the list lacks is refused"
        );
        let quotes = outcome.quotes;
        assert_eq!(
            quotes.len(),
            2,
            "unrequested, unlisted and priceless are left out"
        );
        let btc = &quotes["BTCUSDT"];
        assert_eq!(btc.price, 64_298.1);
        assert_eq!(btc.previous_day_price, Some(64_675.6));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(801_728_667.2), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in a coin reports the units traded.
        let eth = &quotes["ETHBTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
    }

    #[test]
    fn reports_its_own_refusals() {
        let refused = |code: i64| {
            parse(
                Category::Spot,
                Market::Spot,
                &format!(r#"{{"retCode":{code},"retMsg":"No"}}"#),
                &[],
            )
            .unwrap_err()
        };
        let limited = ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited);
        assert_eq!(refused(10_006), limited);
        assert_eq!(refused(10_018), limited);
        assert_eq!(
            refused(10_001),
            ProviderError::refused(DataSource::Bybit, "No")
        );
        assert!(parse(Category::Spot, Market::Spot, "not json", &[]).is_err());
        assert!(parse(Category::Spot, Market::Spot, r#"{"retCode":0}"#, &[]).is_err());
    }

    const TICKERS: &str = r#"{"retCode":0,"result":{"list":[{"symbol":"BTCUSDT","lastPrice":"64298.1","prevPrice24h":"64675.6","volume24h":"1","turnover24h":"2"}]}}"#;

    #[test]
    fn a_round_is_one_request_for_the_whole_spot_ticker_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/tickers", TICKERS);
        let outcome = Bybit::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    degenview_market_core::DataSource::Bybit,
                    "BTCUSDT",
                )],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["BTCUSDT"].price, 64_298.1);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.bybit.com/v5/market/tickers?category=spot".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
    }

    #[test]
    fn a_perpetual_is_priced_from_the_linear_list_under_its_own_name() {
        let rig = Rig::new();
        rig.http.on("/tickers?category=linear", TICKERS);
        let outcome = Bybit::new(&rig.context())
            .fetch_quotes(
                Market::Perpetual,
                &[
                    QuoteRequest::plain(DataSource::Bybit, "BTCUSDT.P"),
                    QuoteRequest::plain(DataSource::Bybit, "GONEUSDT.P"),
                ],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["BTCUSDT.P"].price, 64_298.1);
        assert_eq!(outcome.quotes["BTCUSDT.P"].volume_24h, Some(2.0));
        assert!(outcome.rejected.contains("GONEUSDT.P"));
    }

    #[test]
    fn an_inverse_perpetual_is_priced_from_the_inverse_list_with_its_volume_in_dollars() {
        let rig = Rig::new();
        rig.http.on("/tickers?category=linear", TICKERS);
        rig.http.on(
            "/tickers?category=inverse",
            r#"{"retCode":0,"result":{"list":[{"symbol":"BTCUSD","lastPrice":"48173","prevPrice24h":"48273.9","volume24h":"224781111","turnover24h":"4546.2312"}]}}"#,
        );
        let bybit = Bybit::new(&rig.context());
        let outcome = bybit
            .fetch_quotes(
                Market::Perpetual,
                &[
                    QuoteRequest::plain(DataSource::Bybit, "BTCUSD.P"),
                    QuoteRequest::plain(DataSource::Bybit, "BTCUSDT.P"),
                    QuoteRequest::plain(DataSource::Bybit, "GONEUSD.P"),
                ],
            )
            .expect("priced")
            .outcome;
        let inverse = &outcome.quotes["BTCUSD.P"];
        assert_eq!(inverse.price, 48_173.0);
        assert_eq!(
            (inverse.volume_24h, inverse.volume_kind),
            (Some(224_781_111.0), Some(VolumeKind::QuoteCurrency))
        );
        assert_eq!(outcome.quotes["BTCUSDT.P"].price, 64_298.1);
        assert_eq!(outcome.rejected, HashSet::from(["GONEUSD.P".to_owned()]));
        assert!(outcome.complete);
        assert_eq!(rig.http.sent().len(), 2);
    }

    #[test]
    fn an_empty_list_refuses_no_market() {
        let outcome = parse(
            Category::Linear,
            Market::Perpetual,
            r#"{"retCode":0,"result":{"list":[]}}"#,
            &[&QuoteRequest::plain(DataSource::Bybit, "BTCUSDT.P")],
        )
        .unwrap();
        assert!(!outcome.complete && outcome.rejected.is_empty());
    }

    #[test]
    fn a_refused_region_and_a_rate_limit_are_told_apart() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/tickers", Error::Status(status));
            Bybit::new(&rig.context())
                .fetch_quotes(
                    Market::Spot,
                    &[QuoteRequest::plain(
                        degenview_market_core::DataSource::Bybit,
                        "BTCUSDT",
                    )],
                )
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(403), ErrorKind::Blocked);
        assert_eq!(kind(429), ErrorKind::RateLimited);
    }
}
