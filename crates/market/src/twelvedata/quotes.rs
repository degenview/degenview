//! Twelve Data's prices for a watchlist: `/quote?symbol=A,B` answers each market's last price, the
//! close of the day before and whether the market is open. A credit is taken for every market of
//! a request, so a watchlist is paid for by what is in it; the venue's turn on its budget is
//! waited for where the thread may be held.

use super::TwelveData;
use super::wire::{MARKET_STATUSES, error_of, symbol};
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use serde_json::Value;
use std::collections::HashMap;

/// The most markets one request names, which keeps its address short.
const BATCH: usize = 30;

impl QuoteSource for TwelveData {
    fn batch_size(&self, _: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let key = self.key()?;
        // A name that is no market's is left out, so it cannot spoil the others' request.
        let asked: Vec<(&str, String)> = requests
            .iter()
            .filter_map(|request| {
                let id = request.symbol.as_str();
                Some((id, symbol(id).ok()?))
            })
            .collect();
        if asked.is_empty() {
            return Ok(Fetched::default());
        }
        let names: Vec<&str> = asked.iter().map(|(_, name)| name.as_str()).collect();
        // Every code is percent-encoded before it reaches the address.
        let encoded: Vec<String> = names.iter().map(|name| encode_component(name)).collect();
        // The caller owns backoff: a refused round is not asked again.
        let body = self.api.get(
            &key,
            &format!("/quote?symbol={}", encoded.join(",")),
            MARKET_STATUSES,
            Retry::Never,
        )?;
        let ids: Vec<&str> = asked.iter().map(|(id, _)| *id).collect();
        Ok(parse(&body, &ids)?.into())
    }
}

/// One market's answer, or the refusal it holds.
fn quote(row: &Value) -> Result<SourceQuote, ProviderError> {
    if row.get("status").and_then(Value::as_str) == Some("error") {
        return Err(error_of(row));
    }
    let price = number(row.get("close"))
        .filter(|price| *price > 0.0)
        .ok_or_else(|| ProviderError::new(DataSource::TwelveData, ErrorKind::NoData))?;
    let at = number(row.get("last_quote_at")).or_else(|| number(row.get("timestamp")));
    Ok(SourceQuote {
        price,
        previous_day_price: number(row.get("previous_close")).filter(|price| *price > 0.0),
        volume_24h: None,
        volume_kind: None,
        timestamp_ms: at.map(|seconds| (seconds * 1000.0) as i64),
        market_closed: row.get("is_market_open").and_then(Value::as_bool) == Some(false),
        ..SourceQuote::default()
    })
}

/// A request for one market answers its quote; for several, an object of them by market.
fn parse(body: &str, ids: &[&str]) -> Result<Outcome, ProviderError> {
    let value = json(DataSource::TwelveData, body)?;
    let mut outcome = Outcome::default();
    let mut put = |id: &str, row: &Value| match quote(row) {
        Ok(quote) => {
            outcome.quotes.insert(id.to_owned(), quote);
        }
        Err(error) if error.kind == ErrorKind::UnknownSymbol => {
            outcome.rejected.insert(id.to_owned());
        }
        Err(error) => outcome.failed.push((vec![id.to_owned()], error)),
    };
    if ids.len() == 1 {
        // A refusal of the one market, or of the key, comes as the answer.
        if value.get("status").and_then(Value::as_str) == Some("error")
            && !matches!(value.get("code").and_then(Value::as_u64), Some(400 | 404))
        {
            return Err(error_of(&value));
        }
        put(ids[0], &value);
    } else {
        // The answer to the whole is an error object too when the key is refused.
        if value.get("status").and_then(Value::as_str) == Some("error") {
            return Err(error_of(&value));
        }
        let by_name: HashMap<String, &Value> = value
            .as_object()
            .map(|rows| {
                rows.iter()
                    .map(|(name, row)| (name.to_uppercase(), row))
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            if let Some(row) = by_name.get(&id.to_uppercase()) {
                put(id, row);
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const BATCHED: &str = r#"{
        "AAPL":{"symbol":"AAPL","close":"342.01","previous_close":"340.00","is_market_open":false,"timestamp":1797863400},
        "EUR/USD":{"symbol":"EUR/USD","close":"1.07023","previous_close":"1.07034","is_market_open":true,"last_quote_at":1797942420},
        "ZZZ":{"code":400,"message":"symbol is missing or invalid","status":"error"}
    }"#;

    #[test]
    fn markets_are_priced_in_one_request_and_a_bad_one_is_refused_by_name() {
        let rig = Rig::new();
        rig.credentials.save_twelvedata("k");
        rig.http.on("/api_usage", r#"{"plan_limit":8}"#);
        rig.http.on("/quote", BATCHED);
        let venue = TwelveData::new(&rig.context());
        let requests = [
            QuoteRequest::plain(DataSource::TwelveData, "AAPL"),
            QuoteRequest::plain(DataSource::TwelveData, "EUR/USD"),
            QuoteRequest::plain(DataSource::TwelveData, "ZZZ"),
        ];
        let outcome = venue
            .fetch_quotes(Market::Spot, &requests)
            .expect("prices")
            .outcome;
        let apple = &outcome.quotes["AAPL"];
        assert_eq!(apple.price, 342.01);
        assert_eq!(apple.previous_day_price, Some(340.0));
        assert!(apple.market_closed);
        assert!(!outcome.quotes["EUR/USD"].market_closed);
        assert_eq!(
            outcome.quotes["EUR/USD"].timestamp_ms,
            Some(1_797_942_420_000)
        );
        assert!(outcome.rejected.contains("ZZZ"));
        let sent = rig.http.urls();
        assert_eq!(
            sent.last().map(String::as_str),
            Some("https://api.twelvedata.com/quote?symbol=AAPL,EUR%2FUSD,ZZZ")
        );
    }

    #[test]
    fn symbols_are_percent_encoded_in_the_url() {
        let rig = Rig::new();
        rig.credentials.save_twelvedata("k");
        rig.http.on("/api_usage", r#"{"plan_limit":8}"#);
        rig.http.on("/quote", BATCHED);
        let venue = TwelveData::new(&rig.context());
        let requests = [
            QuoteRequest::plain(DataSource::TwelveData, "AAPL"),
            QuoteRequest::plain(DataSource::TwelveData, "X/Y.Z"),
        ];
        venue.fetch_quotes(Market::Spot, &requests).expect("prices");
        let sent = rig.http.urls();
        let asked = sent.last().map(String::as_str).expect("a quote request");
        assert!(
            asked.contains("symbol=AAPL,X%2FY.Z"),
            "symbols must be encoded: {asked}"
        );
        assert!(
            !asked.contains("X/Y.Z"),
            "raw / must not split the path: {asked}"
        );
    }

    #[test]
    fn one_market_is_answered_as_itself_and_a_refused_key_fails_the_round() {
        let rig = Rig::new();
        rig.credentials.save_twelvedata("k");
        rig.http.on("/api_usage", r#"{"plan_limit":8}"#);
        rig.http.on(
            "/quote",
            r#"{"symbol":"AAPL","close":"342.01","previous_close":"340","is_market_open":true}"#,
        );
        let venue = TwelveData::new(&rig.context());
        let requests = [QuoteRequest::plain(DataSource::TwelveData, "AAPL")];
        let outcome = venue.fetch_quotes(Market::Spot, &requests).unwrap().outcome;
        assert_eq!(outcome.quotes["AAPL"].price, 342.01);

        let outcome = parse(
            r#"{"code":401,"message":"apikey is incorrect","status":"error"}"#,
            &["AAPL"],
        );
        assert_eq!(outcome.unwrap_err().kind, ErrorKind::Unauthorized);
    }
}
