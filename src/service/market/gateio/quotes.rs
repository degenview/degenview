//! Gate.io's prices for a watchlist. `/spot/tickers` answers every spot market in one request,
//! whatever it is asked, and the requested ones are kept.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Gate};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{DOLLAR_QUOTES, json, number};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Gate {
    fn batch_size(&self, _: Market) -> usize {
        2_500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again. The list names no market,
        // so a 400 says nothing about any.
        let body = self.http.fetch(
            DataSource::Gate,
            &Request::get(&format!("{BASE_URL}/tickers"))
                .retry(Retry::Never)
                .statuses(LIST_STATUSES),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// One Gate.io spot ticker (`/spot/tickers` and the `spot.tickers` channel carry the same fields):
/// the market and its price, with the price a day ago taken from the 24h change in percent
/// (`change_percentage`), and the quote-currency volume of a dollar-quoted pair, the units traded
/// otherwise.
pub(super) fn ticker(ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker.get("currency_pair")?.as_str()?.to_uppercase();
    let price = number(ticker.get("last")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(ticker.get("change_percentage"))
            .filter(|percent| percent.is_finite() && *percent > -100.0)
            .map(|percent| price / (1.0 + percent / 100.0)),
        ..SourceQuote::default()
    };
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("quote_volume"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("base_volume")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

/// `/spot/tickers`: every spot market in one answer; the requested ones are kept.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Gate, body)?;
    let tickers: HashMap<String, SourceQuote> = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Gate, "expected a ticker list"))?
        .iter()
        .filter_map(ticker)
        .collect();
    Ok(requests
        .iter()
        .filter_map(|request| {
            let quote = tickers.get(request.symbol.as_str())?;
            Some((request.symbol.as_str().to_owned(), *quote))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::{ErrorKind, Scope};
    use crate::service::market::ports::fakes::{Rig, Sent};
    use crate::service::market::ports::http::Error;
    use crate::service::market::venue::quotes::Outcome;

    #[test]
    fn answers_every_spot_market_with_the_price_a_day_ago_from_the_change() {
        let body = r#"[
            {"currency_pair":"BTC_USDT","last":"65100","change_percentage":"2","base_volume":"14040.69","quote_volume":"908513512.9"},
            {"currency_pair":"ETH_BTC","last":"0.05","change_percentage":"-1.5","base_volume":"2000","quote_volume":"100"},
            {"currency_pair":"DEAD_USDT","last":"0","change_percentage":"0","base_volume":"1","quote_volume":"1"},
            {"currency_pair":"WILD_USDT","last":"1","change_percentage":"-100","base_volume":"1","quote_volume":"1"}
        ]"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::Gate, "BTC_USDT"),
                QuoteRequest::plain(crate::model::DataSource::Gate, "ETH_BTC"),
                QuoteRequest::plain(crate::model::DataSource::Gate, "DEAD_USDT"),
                QuoteRequest::plain(crate::model::DataSource::Gate, "WILD_USDT"),
                QuoteRequest::plain(crate::model::DataSource::Gate, "MISSING_USDT"),
            ],
        )
        .unwrap();
        assert_eq!(
            quotes.len(),
            3,
            "unrequested, unlisted and priceless are left out"
        );
        let btc = &quotes["BTC_USDT"];
        assert_eq!(btc.price, 65_100.0);
        assert!((btc.previous_day_price.unwrap() - 63_823.529).abs() < 0.001);
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(908_513_512.9), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in a coin reports the units traded; a fall of 1.5 % has a higher past.
        let eth = &quotes["ETH_BTC"];
        assert!(eth.previous_day_price.unwrap() > 0.05);
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
        // A change of -100 % leaves no price a day ago to divide by.
        assert_eq!(quotes["WILD_USDT"].previous_day_price, None);
    }

    #[test]
    fn odd_answers_and_refusals() {
        assert!(parse("not json", &[]).is_err());
        assert!(parse(r#"{"label":"INVALID_CURRENCY"}"#, &[]).is_err());
    }

    const TICKERS: &str = r#"[{"currency_pair":"BTC_USDT","last":"65100","change_percentage":"2","base_volume":"1","quote_volume":"2"}]"#;

    fn fetch(rig: &Rig) -> Result<Outcome, ProviderError> {
        Gate::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    crate::model::DataSource::Gate,
                    "BTC_USDT",
                )],
            )
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_request_for_the_whole_list_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/tickers", TICKERS);
        let outcome = fetch(&rig).expect("priced");
        assert_eq!(outcome.quotes["BTC_USDT"].price, 65_100.0);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.gateio.ws/api/v4/spot/tickers".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
            }]
        );
    }

    #[test]
    fn a_refused_region_is_blocked_and_a_400_to_the_whole_list_names_no_market() {
        let failure = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/tickers", Error::Status(status));
            fetch(&rig).unwrap_err().kind
        };
        assert_eq!(failure(403), ErrorKind::Blocked);
        assert_eq!(failure(429), ErrorKind::RateLimited);
        // The list answers every market whatever is asked, so its 400 is the source's own.
        let kind = failure(400);
        assert_eq!(kind, ErrorKind::Transport(Error::Status(400)));
        assert_eq!(kind.scope(), Scope::Source);
    }
}
