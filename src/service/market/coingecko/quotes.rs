//! CoinGecko's prices for a watchlist. One `/coins/markets` call prices every coin id asked for,
//! costing the host's schedule a single slot.

use super::{BASE_URL, CoinGecko, PACE};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{from_change_percent, json, number};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for CoinGecko {
    fn batch_size(&self, _: Market) -> usize {
        250
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let ids = requests
            .iter()
            .map(|request| request.symbol.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let url = format!(
            "{BASE_URL}/coins/markets?vs_currency=usd&ids={ids}\
             &sparkline=false&price_change_percentage=24h&per_page={}",
            requests.len().min(250)
        );
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::CoinGecko,
            &Request::get(&url).retry(Retry::Never).paced(PACE),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// `/coins/markets`: the coins asked for, by id, with the change of the last 24 hours.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::CoinGecko, body)?;
    let coins: HashMap<String, &Value> = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::CoinGecko, "expected a market list"))?
        .iter()
        .filter_map(|coin| Some((coin.get("id")?.as_str()?.to_lowercase(), coin)))
        .collect();
    let mut quotes = HashMap::new();
    for request in requests {
        let Some(coin) = coins.get(request.symbol.as_str()) else {
            continue;
        };
        let Some(price) = number(coin.get("current_price")).filter(|price| *price > 0.0) else {
            continue;
        };
        let mut quote = from_change_percent(price, number(coin.get("price_change_percentage_24h")));
        quote.volume_24h = number(coin.get("total_volume"));
        quote.volume_kind = quote.volume_24h.map(|_| VolumeKind::QuoteCurrency);
        quote.timestamp_ms = coin
            .get("last_updated")
            .and_then(Value::as_str)
            .and_then(crate::calendar::parse_iso8601);
        quotes.insert(request.symbol.as_str().to_owned(), quote);
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::coingecko::INFO;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http::Error;

    #[test]
    fn derives_the_previous_price_from_the_percent_change() {
        let body = r#"[
            {"id":"bitcoin","current_price":110,"price_change_percentage_24h":10,"total_volume":5000,"last_updated":"2024-01-15T15:00:00.123Z"},
            {"id":"dead","current_price":null}
        ]"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::CoinGecko, "Bitcoin"),
                QuoteRequest::plain(crate::model::DataSource::CoinGecko, "dead"),
                QuoteRequest::plain(crate::model::DataSource::CoinGecko, "absent"),
            ],
        )
        .unwrap();
        assert_eq!(quotes.len(), 1);
        let btc = &quotes["bitcoin"];
        assert!((btc.previous_day_price.unwrap() - 100.0).abs() < 1e-9);
        assert_eq!(btc.volume_kind, Some(VolumeKind::QuoteCurrency));
        assert_eq!(btc.timestamp_ms, Some(1_705_330_800_123));
    }

    const MARKETS: &str = r#"[{"id":"bitcoin","current_price":110,"price_change_percentage_24h":10,"total_volume":5000}]"#;

    #[test]
    fn a_round_is_one_markets_request_on_the_hosts_schedule_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/coins/markets", MARKETS);
        let outcome = CoinGecko::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(crate::model::DataSource::CoinGecko, "Bitcoin"),
                    QuoteRequest::plain(crate::model::DataSource::CoinGecko, "dead"),
                ],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["bitcoin"].price, 110.0);
        let [sent] = &rig.http.sent()[..] else {
            panic!("one request");
        };
        assert_eq!(
            sent.url,
            "https://api.coingecko.com/api/v3/coins/markets?vs_currency=usd&ids=bitcoin,dead\
             &sparkline=false&price_change_percentage=24h&per_page=2"
        );
        assert_eq!(sent.retry, Retry::Never);
        assert_eq!(sent.pace, INFO.pace);
        assert!(sent.headers.is_empty());
    }

    #[test]
    fn a_status_means_no_more_than_a_limit_or_a_failure_of_the_endpoint() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/coins/markets", Error::Status(status));
            CoinGecko::new(&rig.context())
                .fetch_quotes(
                    Market::Spot,
                    &[QuoteRequest::plain(
                        crate::model::DataSource::CoinGecko,
                        "bitcoin",
                    )],
                )
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(429), ErrorKind::RateLimited);
        for status in [400, 404] {
            assert_eq!(kind(status), ErrorKind::Transport(Error::Status(status)));
        }
    }
}
