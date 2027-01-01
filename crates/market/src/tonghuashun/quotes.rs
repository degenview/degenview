//! Tonghuashun's snapshot prices: `/api/a-share/prices/snapshot?thscodes=600519.SH,000001.SZ`
//! answers each market's last price, the previous close, the open/high/low and the turnover.
//! A credit is taken for every market of a request, so a watchlist is paid for by what is in it.
//!
//! The snapshot does not return a market's Chinese name: it is looked up from
//! `/api/meta/tickers/search` instead. A `null` field means undisclosed, never zero.

use super::Tonghuashun;
use super::wire::{MARKET_STATUSES, symbol};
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

impl QuoteSource for Tonghuashun {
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
        // Every code is percent-encoded before it reaches the address; a comma inside a code
        // (none today, defensive for the future) must not split the list into two parameters.
        let encoded: Vec<String> = names.iter().map(|name| encode_component(name)).collect();
        // The caller owns backoff: a refused round is not asked again.
        let body = self.api.get(
            &key,
            &format!(
                "/api/a-share/prices/snapshot?thscodes={}",
                encoded.join(",")
            ),
            MARKET_STATUSES,
            Retry::Never,
        )?;
        let ids: Vec<&str> = asked.iter().map(|(id, _)| *id).collect();
        Ok(parse(&body, &ids)?.into())
    }
}

/// One market's answer, or the refusal it holds. `at` is the snapshot's `data.timestamp` in
/// milliseconds (the response envelope's timestamp, not a per-item field).
fn quote(row: &Value, at: Option<i64>) -> Result<SourceQuote, ProviderError> {
    let price = number(row.get("last_price"))
        .filter(|price| *price > 0.0)
        .ok_or_else(|| ProviderError::new(DataSource::Tonghuashun, ErrorKind::NoData))?;
    Ok(SourceQuote {
        price,
        previous_day_price: number(row.get("prev_price")).filter(|price| *price > 0.0),
        volume_24h: None,
        volume_kind: None,
        timestamp_ms: at,
        market_closed: false,
        ..SourceQuote::default()
    })
}

/// A request for one market answers its quote; for several, an object of them by market.
fn parse(body: &str, ids: &[&str]) -> Result<Outcome, ProviderError> {
    let value = json(DataSource::Tonghuashun, body)?;
    let data = value
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::Tonghuashun, "expected a data object")
        })?;
    let rows = data.get("item").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::malformed(DataSource::Tonghuashun, "expected a quote list")
    })?;
    // The snapshot's `data.timestamp` is the freshness of the whole response, in milliseconds.
    let at = data.get("timestamp").and_then(Value::as_i64);
    let mut outcome = Outcome::default();
    let by_thscode: HashMap<String, &Value> = rows
        .iter()
        .filter_map(|row| {
            row.get("thscode")
                .and_then(Value::as_str)
                .map(|thscode| (thscode.to_owned(), row))
        })
        .collect();
    for id in ids {
        let row = match by_thscode.get(*id) {
            Some(row) => row,
            None => {
                outcome.rejected.insert(id.to_string());
                continue;
            }
        };
        match quote(row, at) {
            Ok(quote) => {
                outcome.quotes.insert(id.to_string(), quote);
            }
            Err(error)
                if error.kind == ErrorKind::UnknownSymbol || error.kind == ErrorKind::NoData =>
            {
                outcome.rejected.insert(id.to_string());
            }
            Err(error) => outcome.failed.push((vec![id.to_string()], error)),
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const BATCHED: &str = r#"{
        "code": 0,
        "message": "success",
        "data": {
            "timestamp": 1784275991000,
            "total": 2,
            "item": [
                {"thscode":"600519.SH","ticker":"600519","last_price":1277.8,"price_change":21.8,"price_change_ratio_pct":1.735669,"open_price":1252.08,"high_price":1282,"low_price":1250.21,"prev_price":1256,"volume":3098875,"turnover":3937375200},
                {"thscode":"000001.SZ","ticker":"000001","last_price":0,"price_change":0,"price_change_ratio_pct":0,"open_price":0,"high_price":0,"low_price":0,"prev_price":null,"volume":null,"turnover":null}
            ]
        }
    }"#;

    #[test]
    fn markets_are_priced_in_one_request_and_a_null_price_is_refused() {
        let rig = Rig::new();
        rig.credentials.save_tonghuashun("k");
        rig.http.on("/api/a-share/prices/snapshot", BATCHED);
        let venue = Tonghuashun::new(&rig.context());
        let requests = [
            QuoteRequest::plain(DataSource::Tonghuashun, "600519.SH"),
            QuoteRequest::plain(DataSource::Tonghuashun, "000001.SZ"),
        ];
        let outcome = venue
            .fetch_quotes(Market::Spot, &requests)
            .expect("prices")
            .outcome;
        let maotai = &outcome.quotes["600519.SH"];
        assert_eq!(maotai.price, 1277.8);
        assert_eq!(maotai.previous_day_price, Some(1256.0));
        assert_eq!(maotai.timestamp_ms, Some(1_784_275_991_000));
        // A zero or null price means no data: the market is refused, not priced at zero.
        assert!(outcome.rejected.contains("000001.SZ"));
        let sent = rig.http.urls();
        assert_eq!(
            sent.last().map(String::as_str),
            Some(
                "https://fuyao.aicubes.cn/api/a-share/prices/snapshot?thscodes=600519.SH,000001.SZ"
            )
        );
    }

    #[test]
    fn a_refused_key_fails_the_round() {
        let rig = Rig::new();
        rig.credentials.save_tonghuashun("k");
        rig.http.on(
            "/api/a-share/prices/snapshot",
            r#"{"code":2001,"message":"unauthorized","data":null}"#,
        );
        let venue = Tonghuashun::new(&rig.context());
        let requests = [QuoteRequest::plain(DataSource::Tonghuashun, "600519.SH")];
        let error = venue
            .fetch_quotes(Market::Spot, &requests)
            .expect_err("refused key");
        assert_eq!(error.kind, ErrorKind::Unauthorized);
    }

    #[test]
    fn codes_are_percent_encoded_in_the_url() {
        let rig = Rig::new();
        rig.credentials.save_tonghuashun("k");
        rig.http.on("/api/a-share/prices/snapshot", BATCHED);
        let venue = Tonghuashun::new(&rig.context());
        let requests = [
            QuoteRequest::plain(DataSource::Tonghuashun, "600519.SH"),
            QuoteRequest::plain(DataSource::Tonghuashun, "000001.SZ#X"),
        ];
        venue.fetch_quotes(Market::Spot, &requests).expect("prices");
        let sent = rig.http.urls();
        let asked = sent.last().map(String::as_str).expect("a quote request");
        assert!(
            asked.contains("thscodes=600519.SH,000001.SZ%23X"),
            "codes must be encoded: {asked}"
        );
        assert!(
            !asked.contains("thscodes=600519.SH,000001.SZ#X"),
            "raw # must not start a fragment: {asked}"
        );
    }
}
