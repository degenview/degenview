//! BingX's prices for a watchlist. A market kind's ticker list answers every market of it in one
//! request, and the requested ones are kept; those a list lacks do not exist.

use super::wire::{STATUSES, data_of, listing, native};
use super::{BASE_URL, BingX};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl QuoteSource for BingX {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every market of the kind, so a round is one request however many rows.
        5_000
    }

    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let path = match market {
            Market::Spot => "spot/v1/ticker/24hr",
            Market::Perpetual => "swap/v2/quote/ticker",
        };
        let url = format!("{BASE_URL}/{path}");
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            listing(market),
            &Request::get(&url).retry(Retry::Never).statuses(STATUSES),
        )?;
        parse(market, &body, requests).map(Fetched::from)
    }
}

/// One BingX ticker: its market's name (`BTC-USDT`) and price, the price a day ago it states as
/// `openPrice` (its own change is measured from it) and the turnover as the volume of a
/// dollar-quoted market, the units traded otherwise.
fn ticker(row: &Value) -> Option<(String, SourceQuote)> {
    let symbol = row.get("symbol")?.as_str()?.to_uppercase();
    let price = number(row.get("lastPrice")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(row.get("openPrice")).filter(|open| *open > 0.0),
        ..SourceQuote::default()
    };
    let dollar_quoted = symbol
        .rsplit('-')
        .next()
        .is_some_and(|quote| DOLLAR_QUOTES.contains(&quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(row.get("quoteVolume"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(row.get("volume")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((symbol, quote))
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
        let Some((name, _)) = native(symbol) else {
            if outcome.complete {
                outcome.rejected.insert(symbol.to_owned());
            }
            continue;
        };
        if let Some(quote) = tickers.get(&name) {
            outcome.quotes.insert(symbol.to_owned(), quote.clone());
        } else if outcome.complete && !listed.contains(&name) {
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
        QuoteRequest::plain(DataSource::BingX, symbol)
    }

    #[test]
    fn a_spot_round_is_one_request_for_the_whole_list() {
        let rig = Rig::new();
        rig.http.on(
            "/spot/v1/ticker/24hr",
            r#"{"code":0,"timestamp":1,"data":[
                {"symbol":"BTC-USDT","openPrice":45052.47,"lastPrice":45334.84,"priceChangePercent":"0.63%","volume":1622.74,"quoteVolume":73299889.25},
                {"symbol":"ETH-BTC","openPrice":0.05,"lastPrice":0.051,"volume":2000,"quoteVolume":100},
                {"symbol":"DEAD-USDT","openPrice":0,"lastPrice":0,"volume":1,"quoteVolume":1}
            ]}"#,
        );
        let outcome = BingX::new(&rig.context())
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
                url: "https://open-api.bingx.com/openApi/spot/v1/ticker/24hr".to_owned(),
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
        assert_eq!(btc.price, 45_334.84);
        assert_eq!(btc.previous_day_price, Some(45_052.47));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(73_299_889.25), Some(VolumeKind::QuoteCurrency))
        );
        assert_eq!(outcome.quotes["ETHBTC"].volume_kind, Some(VolumeKind::Base));
    }

    #[test]
    fn a_perpetual_is_priced_from_the_swap_list_under_its_own_name() {
        let rig = Rig::new();
        rig.http.on(
            "/swap/v2/quote/ticker",
            r#"{"code":0,"msg":"","data":[{"symbol":"BTC-USDT","priceChange":"278.8","priceChangePercent":"0.62","lastPrice":"45337.2","volume":"23078.55","quoteVolume":"1041224591.29","openPrice":"45058.4"}]}"#,
        );
        let outcome = BingX::new(&rig.context())
            .fetch_quotes(Market::Perpetual, &[request("BTCUSDT.P")])
            .expect("priced")
            .outcome;
        let quote = &outcome.quotes["BTCUSDT.P"];
        assert_eq!(quote.price, 45_337.2);
        assert_eq!(quote.previous_day_price, Some(45_058.4));
        assert_eq!(quote.volume_24h, Some(1_041_224_591.29));
    }

    #[test]
    fn an_empty_list_refuses_no_market() {
        let outcome = parse(
            Market::Spot,
            r#"{"code":0,"data":[]}"#,
            &[request("BTCUSDT")],
        )
        .unwrap();
        assert!(!outcome.complete && outcome.rejected.is_empty());
    }
}
