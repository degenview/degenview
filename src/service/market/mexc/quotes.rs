//! MEXC's prices for a watchlist. `/ticker/24hr` answers every spot market in one request, whatever
//! it is asked, and the requested ones are kept.

use super::wire::{LIST_STATUSES, rows_of};
use super::{BASE_URL, Mexc};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::Asked;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{DOLLAR_QUOTES, number};
use std::collections::HashMap;

impl QuoteSource for Mexc {
    fn batch_size(&self, _: Market) -> usize {
        2_500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again. The list names no market,
        // so a 400 says nothing about any.
        let body = self.http.fetch(
            DataSource::Mexc,
            &Request::get(&format!("{BASE_URL}/ticker/24hr"))
                .retry(Retry::Never)
                .statuses(LIST_STATUSES),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// `/ticker/24hr`: every spot market in one answer (its `symbols` parameter is ignored); the
/// requested ones are kept. `openPrice` is the price 24 hours ago, so the change is a real rolling
/// one, and the quote-currency volume of a dollar-quoted pair is `quoteVolume`.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let tickers: HashMap<String, SourceQuote> = rows_of(body, Asked::List)?
        .iter()
        .filter_map(|ticker| {
            let id = ticker.get("symbol")?.as_str()?.to_uppercase();
            let price = number(ticker.get("lastPrice")).filter(|price| *price > 0.0)?;
            let mut quote = SourceQuote {
                price,
                previous_day_price: number(ticker.get("openPrice")).filter(|open| *open > 0.0),
                ..SourceQuote::default()
            };
            let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
            if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("quoteVolume"))) {
                quote.volume_24h = Some(turnover);
                quote.volume_kind = Some(VolumeKind::QuoteCurrency);
            } else if let Some(units) = number(ticker.get("volume")) {
                quote.volume_24h = Some(units);
                quote.volume_kind = Some(VolumeKind::Base);
            }
            Some((id, quote))
        })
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
    fn answers_every_spot_market_with_the_price_24_hours_ago() {
        let body = r#"[
            {"symbol":"BTCUSDT","lastPrice":"64990.71","openPrice":"64185.22","volume":"5486.66","quoteVolume":"354947733.48"},
            {"symbol":"ETHBTC","lastPrice":"0.05","openPrice":"0.049","volume":"2000","quoteVolume":"100"},
            {"symbol":"DEADUSDT","lastPrice":"0","openPrice":"1","volume":"1","quoteVolume":"1"},
            {"symbol":"NEWUSDT","lastPrice":"2","openPrice":"0","volume":"1","quoteVolume":"2"}
        ]"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::Mexc, "BTCUSDT"),
                QuoteRequest::plain(crate::model::DataSource::Mexc, "ETHBTC"),
                QuoteRequest::plain(crate::model::DataSource::Mexc, "DEADUSDT"),
                QuoteRequest::plain(crate::model::DataSource::Mexc, "NEWUSDT"),
                QuoteRequest::plain(crate::model::DataSource::Mexc, "MISSINGUSDT"),
            ],
        )
        .unwrap();
        assert_eq!(
            quotes.len(),
            3,
            "unrequested, unlisted and priceless are left out"
        );
        let btc = &quotes["BTCUSDT"];
        assert_eq!(btc.price, 64_990.71);
        assert_eq!(btc.previous_day_price, Some(64_185.22));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(354_947_733.48), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in a coin reports the units traded.
        let eth = &quotes["ETHBTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
        // A market with no open price has no reference rather than a division by zero.
        assert_eq!(quotes["NEWUSDT"].previous_day_price, None);
    }

    #[test]
    fn odd_answers_and_refusals() {
        assert!(parse("not json", &[]).is_err());
        // The venue's own envelope reader says what the refusal is, as it does for candles.
        let kind = |body| parse(body, &[]).unwrap_err().kind;
        // The whole ticker names no symbol, so "invalid symbol" cannot be about one of them.
        assert_eq!(
            kind(r#"{"code":-1121,"msg":"Invalid symbol."}"#),
            ErrorKind::Refused(Some("Invalid symbol.".to_owned()))
        );
        assert_eq!(
            kind(r#"{"code":-1003,"msg":"Too many requests"}"#),
            ErrorKind::RateLimited
        );
        assert_eq!(
            kind(r#"{"code":-1100,"msg":"Illegal characters"}"#),
            ErrorKind::Refused(Some("Illegal characters".to_owned()))
        );
    }

    const TICKERS: &str = r#"[{"symbol":"BTCUSDT","lastPrice":"64990.71","openPrice":"64185.22","volume":"1","quoteVolume":"2"}]"#;

    fn fetch(rig: &Rig) -> Result<Outcome, ProviderError> {
        Mexc::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    crate::model::DataSource::Mexc,
                    "BTCUSDT",
                )],
            )
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_request_for_the_whole_list_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/ticker/24hr", TICKERS);
        let outcome = fetch(&rig).expect("priced");
        assert_eq!(outcome.quotes["BTCUSDT"].price, 64_990.71);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.mexc.com/api/v3/ticker/24hr".to_owned(),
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
            rig.http.fail("/ticker/24hr", Error::Status(status));
            fetch(&rig).unwrap_err().kind
        };
        assert_eq!(failure(403), ErrorKind::Blocked);
        assert_eq!(failure(429), ErrorKind::RateLimited);
        let kind = failure(400);
        assert_eq!(kind, ErrorKind::Transport(Error::Status(400)));
        assert_eq!(kind.scope(), Scope::Source);
    }
}
