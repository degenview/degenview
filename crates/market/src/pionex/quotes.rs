//! Pionex's prices for a watchlist. A market kind's ticker list answers every market of it in one
//! request, and the requested ones are kept; those a list lacks do not exist.

use super::catalog::kind;
use super::wire::{native, rows};
use super::{BASE_URL, Pionex};
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Pionex {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every market of the kind, so a round is one request however many rows.
        2_500
    }

    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let url = format!("{BASE_URL}/market/tickers?type={}", kind(market));
        // The caller owns backoff: a refused round is not asked again.
        let body = self.get(market, &url, 1, Retry::Never)?;
        Ok(Fetched::from(outcome(
            &rows(market, &body, "tickers")?,
            requests,
        )))
    }
}

/// A ticker's price, the price 24 hours ago (`open`), and the turnover as the volume of a
/// dollar-quoted market, the units traded otherwise.
fn quote(symbol: &str, row: &Value) -> Option<SourceQuote> {
    let price = number(row.get("close")).filter(|price| *price > 0.0)?;
    let dollar_quoted = symbol
        .split('_')
        .nth(1)
        .is_some_and(|quote| DOLLAR_QUOTES.contains(&quote));
    let (field, volume_kind) = if dollar_quoted {
        ("amount", VolumeKind::QuoteCurrency)
    } else {
        ("volume", VolumeKind::Base)
    };
    let volume_24h = number(row.get(field));
    Some(SourceQuote {
        price,
        previous_day_price: number(row.get("open")).filter(|open| *open > 0.0),
        volume_24h,
        volume_kind: volume_24h.map(|_| volume_kind),
        // `time` is when the list was made: a market nothing traded in for days has it too.
        timestamp_ms: row.get("time").and_then(Value::as_i64),
        trade_time_unknown: true,
        ..SourceQuote::default()
    })
}

/// The requested markets of a kind's whole list; those a list that holds anything lacks are
/// refused by name.
fn outcome(tickers: &[Value], requests: &[QuoteRequest]) -> Outcome {
    let listed: HashMap<&str, &Value> = tickers
        .iter()
        .filter_map(|row| Some((row.get("symbol")?.as_str()?, row)))
        .collect();
    let mut outcome = Outcome {
        // An empty list says nothing about any market.
        complete: !listed.is_empty(),
        ..Outcome::default()
    };
    for request in requests {
        let id = request.symbol.as_str();
        let name = native(id).map(|(name, _)| name);
        match name.and_then(|name| Some((listed.get(name.as_str())?, name))) {
            Some((row, name)) => {
                if let Some(quote) = quote(&name, row) {
                    outcome.quotes.insert(id.to_owned(), quote);
                }
            }
            None if outcome.complete => {
                outcome.rejected.insert(id.to_owned());
            }
            None => {}
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::DataSource;
    use std::collections::HashSet;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest::plain(DataSource::Pionex, symbol)
    }

    #[test]
    fn a_round_is_one_request_for_the_whole_list_of_the_kind() {
        let rig = Rig::new();
        rig.http.on(
            "/market/tickers?type=PERP",
            r#"{"result":true,"data":{"tickers":[
                {"symbol":"BTC_USDT_PERP","time":1,"open":"48627.6","close":"50991.7","volume":"35486.5","amount":"1780713685.8"},
                {"symbol":"ETH_BTC_PERP","time":1,"open":"0.05","close":"0.051","volume":"2000","amount":"100"},
                {"symbol":"DEAD_USDT_PERP","time":1,"open":"0","close":"0","volume":"0","amount":"0"}
            ]}}"#,
        );
        let outcome = Pionex::new(&rig.context())
            .fetch_quotes(
                Market::Perpetual,
                &["BTCUSDT.P", "ETHBTC.P", "DEADUSDT.P", "GONEUSDT.P"].map(request),
            )
            .expect("priced")
            .outcome;
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].retry, Retry::Never);
        assert_eq!(outcome.rejected, HashSet::from(["GONEUSDT.P".to_owned()]));
        assert_eq!(outcome.quotes.len(), 2);
        let btc = &outcome.quotes["BTCUSDT.P"];
        assert_eq!(
            (btc.price, btc.previous_day_price),
            (50_991.7, Some(48_627.6))
        );
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(1_780_713_685.8), Some(VolumeKind::QuoteCurrency))
        );
        assert!(btc.trade_time_unknown);
        let eth = &outcome.quotes["ETHBTC.P"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
    }

    #[test]
    fn an_empty_list_refuses_no_market() {
        let outcome = outcome(&[], &[request("BTCUSDT")]);
        assert!(!outcome.complete && outcome.rejected.is_empty());
    }
}
