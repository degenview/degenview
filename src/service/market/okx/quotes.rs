//! OKX's prices for a watchlist. `/market/tickers?instType=SPOT` answers every spot market in one
//! request, and the requested ones are kept.

use super::wire::data_rows;
use super::{BASE_URL, Okx};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::Asked;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{DOLLAR_QUOTES, number};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Okx {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every spot market, so a round is one request however many rows.
        2_000
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::Okx,
            &Request::get(&format!("{BASE_URL}/market/tickers?instType=SPOT")).retry(Retry::Never),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// One OKX spot ticker (`/market/tickers` and the `tickers` channel carry the same fields): the
/// market's id and its price, with the change measured against the rolling 24h open.
pub(super) fn ticker(ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker.get("instId")?.as_str()?.to_uppercase();
    let price = number(ticker.get("last")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(ticker.get("open24h")).filter(|open| *open > 0.0),
        timestamp_ms: number(ticker.get("ts")).map(|ms| ms as i64),
        ..SourceQuote::default()
    };
    // Turnover is only a dollar figure on a dollar-quoted pair; otherwise report units traded.
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("volCcy24h"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("vol24h")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

/// `/market/tickers?instType=SPOT`: every spot market in one answer; the requested ones are kept.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let tickers: HashMap<String, SourceQuote> = data_rows(body, Asked::List)?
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
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::{Rig, Sent};
    use crate::service::market::ports::http::Error;

    #[test]
    fn answers_every_spot_market_and_the_requested_ones_are_kept() {
        let body = r#"{"code":"0","data":[
            {"instId":"BTC-USDT","last":"64370.7","open24h":"64561.6","vol24h":"10021.2","volCcy24h":"648492231.3","ts":"1794904542764"},
            {"instId":"ETH-BTC","last":"0.05","open24h":"0.049","vol24h":"2000","volCcy24h":"100","ts":"1794904542765"},
            {"instId":"DEAD-USDT","last":"0","open24h":"1","vol24h":"1","volCcy24h":"1","ts":"1"},
            {"instId":"SOL-USDT","last":"150","open24h":"","vol24h":"5","volCcy24h":"750","ts":"1794904542766"}
        ]}"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::Okx, "BTC-USDT"),
                QuoteRequest::plain(crate::model::DataSource::Okx, "ETH-BTC"),
                QuoteRequest::plain(crate::model::DataSource::Okx, "DEAD-USDT"),
                QuoteRequest::plain(crate::model::DataSource::Okx, "MISSING-USDT"),
            ],
        )
        .unwrap();
        assert_eq!(
            quotes.len(),
            2,
            "unrequested, unlisted and priceless are left out"
        );
        let btc = &quotes["BTC-USDT"];
        assert_eq!(btc.price, 64_370.7);
        assert_eq!(btc.previous_day_price, Some(64_561.6));
        assert_eq!(btc.timestamp_ms, Some(1_794_904_542_764));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(648_492_231.3), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in BTC reports the units traded, not a dollar figure.
        let eth = &quotes["ETH-BTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
        // An empty open is no reference.
        let (_, sol) = ticker(
            &serde_json::json!({"instId":"SOL-USDT","last":"150","open24h":"","vol24h":"5","volCcy24h":"750"}),
        )
        .unwrap();
        assert_eq!(sol.previous_day_price, None);
    }

    #[test]
    fn reports_its_own_error_and_odd_answers() {
        let failure = parse(
            r#"{"code":"50011","msg":"Too many requests","data":[]}"#,
            &[],
        );
        assert_eq!(
            failure.unwrap_err(),
            ProviderError::new(DataSource::Okx, ErrorKind::RateLimited)
        );
        let refused = parse(r#"{"code":"50013","msg":"System is busy","data":[]}"#, &[]);
        assert_eq!(
            refused.unwrap_err(),
            ProviderError::refused(DataSource::Okx, "System is busy")
        );
        // A refusal that gives no reason has none to word.
        let silent = parse(r#"{"code":"50013","msg":"","data":[]}"#, &[]);
        assert_eq!(
            silent.unwrap_err(),
            ProviderError::new(DataSource::Okx, ErrorKind::Refused(None))
        );
        // "Instrument does not exist" is about an instrument the request named, and the ticker
        // list names none: here it is the venue's refusal, which backs the source off.
        let unknown = parse(
            r#"{"code":"51001","msg":"Instrument ID does not exist","data":[]}"#,
            &[],
        );
        assert_eq!(
            unknown.unwrap_err(),
            ProviderError::refused(DataSource::Okx, "Instrument ID does not exist")
        );
        assert!(parse("not json", &[]).is_err());
        assert!(parse(r#"{"code":"0"}"#, &[]).is_err());
    }

    const TICKERS: &str = r#"{"code":"0","data":[{"instId":"BTC-USDT","last":"64370.7","open24h":"64561.6","vol24h":"1","volCcy24h":"2","ts":"1"}]}"#;

    #[test]
    fn a_round_is_one_request_for_the_whole_spot_ticker_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/market/tickers", TICKERS);
        let outcome = Okx::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    crate::model::DataSource::Okx,
                    "BTC-USDT",
                )],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["BTC-USDT"].price, 64_370.7);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://www.okx.com/api/v5/market/tickers?instType=SPOT".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
            }]
        );
    }

    #[test]
    fn a_status_means_no_more_than_a_limit_or_a_failure_of_the_endpoint() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/market/tickers", Error::Status(status));
            Okx::new(&rig.context())
                .fetch_quotes(
                    Market::Spot,
                    &[QuoteRequest::plain(
                        crate::model::DataSource::Okx,
                        "BTC-USDT",
                    )],
                )
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(429), ErrorKind::RateLimited);
        assert_eq!(kind(400), ErrorKind::Transport(Error::Status(400)));
    }
}
