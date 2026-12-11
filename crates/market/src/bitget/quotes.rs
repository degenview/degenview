//! Bitget's prices for a watchlist. A market kind's `tickers` answers every market of it in one
//! request, and the requested ones are kept; those a list lacks do not exist.

use super::wire::{LIST_STATUSES, data_of, endpoint, listing};
use super::{BASE_URL, Bitget};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, from_change_percent, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl QuoteSource for Bitget {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every market of the kind, so a round is one request however many rows.
        5_000
    }

    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let (path, product) = endpoint(market);
        let mut url = format!("{BASE_URL}/{path}/market/tickers");
        if !product.is_empty() {
            url.push('?');
            url.push_str(product);
        }
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            listing(market),
            &Request::get(&url)
                .retry(Retry::Never)
                .statuses(LIST_STATUSES),
        )?;
        parse(market, &body, requests).map(Fetched::from)
    }
}

/// One Bitget ticker: the pair and its price, with the change measured against the price 24 hours
/// ago and the turnover as the volume of a dollar-quoted pair, the units traded otherwise. The
/// price 24 hours ago comes from `change24h`, a fraction: the spot socket's `open24h` is another
/// price, which that field and the spot list's `open` do not agree with (measured 2026-12-04).
/// REST names the pair `symbol`, the socket `instId`.
pub(super) fn ticker(ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker
        .get("instId")
        .or_else(|| ticker.get("symbol"))?
        .as_str()?
        .to_uppercase();
    let price = number(ticker.get("lastPr")).filter(|price| *price > 0.0)?;
    let change = number(ticker.get("change24h")).map(|fraction| fraction * 100.0);
    let mut quote = from_change_percent(price, change);
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("quoteVolume"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("baseVolume")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

/// Every market of `market`'s kind in one answer; the requested ones are kept, and those a list
/// that holds anything lacks are refused by name.
fn parse(market: Market, body: &str, requests: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
    let data = data_of(market, body)?;
    let rows = data
        .as_array()
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a ticker list"))?;
    let listed: HashSet<String> = rows
        .iter()
        .filter_map(|row| Some(row.get("symbol")?.as_str()?.to_uppercase()))
        .collect();
    let tickers: HashMap<String, SourceQuote> = rows.iter().filter_map(ticker).collect();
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
    use crate::ports::fakes::{Rig, Sent};
    use degenview_market_core::DataSource;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest::plain(DataSource::Bitget, symbol)
    }

    #[test]
    fn a_spot_round_is_one_request_for_the_whole_list() {
        let rig = Rig::new();
        rig.http.on(
            "/spot/market/tickers",
            r#"{"code":"00000","data":[
                {"symbol":"BTCUSDT","lastPr":"49023.42","change24h":"-0.05","baseVolume":"22770","quoteVolume":"1177669788"},
                {"symbol":"ETHBTC","lastPr":"0.05","change24h":"0.02","baseVolume":"2000","quoteVolume":"100"},
                {"symbol":"DEADUSDT","lastPr":"0","change24h":"0","baseVolume":"1","quoteVolume":"1"}
            ]}"#,
        );
        let outcome = Bitget::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    request("BTCUSDT"),
                    request("ETHBTC"),
                    request("DEADUSDT"),
                    request("GONEUSDT"),
                ],
            )
            .expect("priced")
            .outcome;
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.bitget.com/api/v2/spot/market/tickers".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
        assert_eq!(outcome.rejected, HashSet::from(["GONEUSDT".to_owned()]));
        assert_eq!(outcome.quotes.len(), 2);
        let btc = &outcome.quotes["BTCUSDT"];
        assert_eq!(btc.previous_day_price.map(f64::round), Some(51_604.0));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(1_177_669_788.0), Some(VolumeKind::QuoteCurrency))
        );
        assert_eq!(outcome.quotes["ETHBTC"].volume_kind, Some(VolumeKind::Base));
    }

    #[test]
    fn a_perpetual_is_priced_from_the_futures_list_under_its_own_name() {
        let rig = Rig::new();
        rig.http.on(
            "/mix/market/tickers?productType=USDT-FUTURES",
            r#"{"code":"00000","data":[{"symbol":"BTCUSDT","lastPr":"48984","change24h":"-0.1","quoteVolume":"2","baseVolume":"1"}]}"#,
        );
        let outcome = Bitget::new(&rig.context())
            .fetch_quotes(Market::Perpetual, &[request("BTCUSDT.P")])
            .expect("priced")
            .outcome;
        assert_eq!(
            outcome.quotes["BTCUSDT.P"]
                .previous_day_price
                .map(f64::round),
            Some(54_427.0)
        );
    }

    #[test]
    fn an_empty_list_refuses_no_market() {
        let outcome = parse(
            Market::Spot,
            r#"{"code":"00000","data":[]}"#,
            &[request("BTCUSDT")],
        )
        .unwrap();
        assert!(!outcome.complete && outcome.rejected.is_empty());
    }
}
