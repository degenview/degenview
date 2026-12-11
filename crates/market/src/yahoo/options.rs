//! Option chains: `v7/finance/options/{symbol}?date=` answers
//! `{"optionChain":{"result":[{"underlyingSymbol","expirationDates","quote",
//! "options":[{"expirationDate","calls","puts"}]}]}}`, one expiry at a time (the soonest without
//! `date`). A date is the UTC midnight of the expiry, in seconds. Any figure of a contract may be
//! left out. Sent with the cookie and crumb from the first request. Wire format adapted from yfinance-rs (MIT), see `NOTICE.md`.

use super::Yahoo;
use super::auth::Auth;
use super::wire::{
    CHART_STATUSES, OPTIONS_URL, api_error, is_symbol, is_us_stock, json, path_segment,
};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::options::{OptionChain, OptionChains, OptionQuote};
use crate::venue::ticker::number;
use degenview_market_core::DataSource;
use degenview_market_core::market::option;
use serde_json::Value;

const DAY_S: i64 = 86_400;

impl OptionChains for Yahoo {
    fn fetch_option_chain(
        &self,
        underlying: &str,
        expiry: Option<i64>,
    ) -> Result<OptionChain, ProviderError> {
        let underlying = underlying.trim().to_uppercase();
        if !is_symbol(&underlying) {
            return Err(unknown());
        }
        let mut url = format!("{OPTIONS_URL}/{}", path_segment(&underlying));
        if let Some(day) = expiry {
            url.push_str(&format!("?date={}", day * DAY_S));
        }
        let body = self.send(&url, Auth::Session, CHART_STATUSES)?;
        parse(&body)
    }
}

fn unknown() -> ProviderError {
    ProviderError::new(DataSource::Yahoo, ErrorKind::UnknownSymbol)
}

fn parse(body: &str) -> Result<OptionChain, ProviderError> {
    let value = json(body)?;
    if let Some(error) = value.pointer("/optionChain/error").filter(|e| !e.is_null()) {
        return Err(api_error(error));
    }
    let results = value
        .pointer("/optionChain/result")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no option chain"))?;
    let result = results.first().ok_or_else(unknown)?;
    let quote = result.get("quote");
    let text = |name: &str| quote?.get(name)?.as_str();
    // Only the options on a US share or fund: what the chart of one is checked to be.
    if !is_us_stock(text("exchange"), text("quoteType"), text("currency")) {
        return Err(unknown());
    }
    let underlying = result
        .get("underlyingSymbol")
        .and_then(Value::as_str)
        .or_else(|| text("symbol"))
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no underlying"))?
        .to_uppercase();
    let mut expiries: Vec<i64> = result
        .get("expirationDates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .map(|seconds| seconds.div_euclid(DAY_S))
        .collect();
    expiries.sort_unstable();
    expiries.dedup();
    let listed = result.pointer("/options/0");
    let side = |name: &str| {
        let mut quotes: Vec<OptionQuote> = listed
            .and_then(|listed| listed.get(name))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(contract)
            .collect();
        quotes.sort_by(|a, b| a.strike.total_cmp(&b.strike));
        quotes
    };
    Ok(OptionChain {
        underlying,
        underlying_price: number(quote.and_then(|quote| quote.get("regularMarketPrice")))
            .filter(|price| *price > 0.0),
        expiry: listed
            .and_then(|listed| listed.get("expirationDate"))
            .and_then(Value::as_i64)
            .map(|seconds| seconds.div_euclid(DAY_S)),
        calls: side("calls"),
        puts: side("puts"),
        expiries,
    })
}

/// One contract; `None` for an entry whose symbol is not one that can be charted.
fn contract(entry: &Value) -> Option<OptionQuote> {
    let symbol = entry.get("contractSymbol")?.as_str()?;
    let read = option::parse(symbol)?;
    // Yahoo writes `0` for a side nobody is on.
    let price = |name: &str| number(entry.get(name)).filter(|price| *price > 0.0);
    let count = |name: &str| entry.get(name).and_then(Value::as_u64);
    let (bid, ask) = (price("bid"), price("ask"));
    Some(OptionQuote {
        symbol: symbol.to_uppercase(),
        strike: read.strike(),
        last: price("lastPrice"),
        bid,
        ask,
        volume: count("volume"),
        open_interest: count("openInterest"),
        // Yahoo works it out from the quote. With nobody on either side (before the open) what it
        // sends is a leftover of that sum, such as 3.1% for every strike.
        implied_volatility: price("impliedVolatility").filter(|_| bid.or(ask).is_some()),
        in_the_money: entry.get("inTheMoney").and_then(Value::as_bool) == Some(true),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::yahoo::tests::venue;

    // 2026-12-18 and 2027-01-15 as Yahoo writes them: UTC midnight, in seconds.
    const CHAIN: &str = r#"{"optionChain":{"result":[{"underlyingSymbol":"AAPL",
        "expirationDates":[1797552000,1799971200],
        "quote":{"symbol":"AAPL","exchange":"NMS","quoteType":"EQUITY","currency":"USD",
            "regularMarketPrice":201.5},
        "options":[{"expirationDate":1797552000,"calls":[
            {"contractSymbol":"AAPL261218C00210000","strike":210.0,"lastPrice":1.2},
            {"contractSymbol":"AAPL261218C00200000","strike":200.0,"lastPrice":4.35,"bid":4.3,
             "ask":4.4,"volume":1200,"openInterest":5400,"impliedVolatility":0.25,
             "inTheMoney":true},
            {"strike":220.0}],
            "puts":[{"contractSymbol":"AAPL261218P00200000","strike":200.0,"lastPrice":2.1,
             "bid":0.0,"ask":0.0,"impliedVolatility":0.0312596875}]}]}],"error":null}}"#;

    #[test]
    fn a_chain_lists_its_dates_and_the_contracts_of_one_lowest_strike_first() {
        let chain = parse(CHAIN).expect("chain");
        assert_eq!(chain.underlying, "AAPL");
        assert_eq!(chain.underlying_price, Some(201.5));
        assert_eq!(chain.expiries.len(), 2);
        assert_eq!(chain.expiry, Some(chain.expiries[0]));
        let strikes: Vec<f64> = chain.calls.iter().map(|call| call.strike).collect();
        assert_eq!(
            strikes,
            [200.0, 210.0],
            "an entry with no symbol is left out"
        );
        let at = &chain.calls[0];
        assert_eq!(
            (at.last, at.bid, at.ask),
            (Some(4.35), Some(4.3), Some(4.4))
        );
        assert_eq!((at.volume, at.open_interest), (Some(1200), Some(5400)));
        assert_eq!(at.implied_volatility, Some(0.25));
        assert!(at.in_the_money);
        // What Yahoo leaves out or writes as zero is unknown, not zero.
        assert_eq!((chain.puts[0].bid, chain.puts[0].ask), (None, None));
        assert_eq!(chain.puts[0].implied_volatility, None, "nobody quotes it");
        assert_eq!(chain.calls[1].volume, None);
    }

    #[test]
    fn a_chain_is_asked_for_with_the_cookie_and_crumb_and_the_expirys_utc_midnight() {
        let rig = Rig::new();
        rig.http
            .on_raw("fc.yahoo.com", 404, "", &["A3=cookie; Path=/"]);
        rig.http.on("getcrumb", "crumb1");
        rig.http.on("/v7/finance/options/", CHAIN);
        rig.http.on("/v7/finance/options/", CHAIN);
        let day = parse(CHAIN).expect("chain").expiries[0];
        let yahoo = venue(&rig);
        for _ in 0..2 {
            yahoo.fetch_option_chain("aapl", Some(day)).expect("chain");
        }
        let chains: Vec<_> = rig
            .http
            .sent()
            .into_iter()
            .filter(|sent| sent.url.contains("/v7/finance/options/"))
            .collect();
        // None goes bare, and the session of the first is reused by the second.
        assert_eq!(chains.len(), 2);
        for sent in chains {
            assert_eq!(
                sent.url,
                "https://query1.finance.yahoo.com/v7/finance/options/AAPL?date=1797552000&crumb=crumb1"
            );
            assert!(
                sent.headers
                    .contains(&("Cookie".to_owned(), "A3=cookie".to_owned())),
                "{:?}",
                sent.headers
            );
        }
    }

    #[test]
    fn a_market_with_no_options_has_no_dates_and_one_unknown_is_an_error() {
        let none = r#"{"optionChain":{"result":[{"underlyingSymbol":"XYZ","expirationDates":[],
            "quote":{"exchange":"NYQ","quoteType":"EQUITY","currency":"USD"},"options":[]}]}}"#;
        let chain = parse(none).expect("an answer");
        assert!(chain.expiries.is_empty() && chain.expiry.is_none() && chain.calls.is_empty());
        let unlisted = r#"{"optionChain":{"result":[],"error":null}}"#;
        assert_eq!(parse(unlisted), Err(unknown()));
        // A London share is not one whose options are charted here.
        let abroad = r#"{"optionChain":{"result":[{"underlyingSymbol":"VOD.L",
            "quote":{"exchange":"LSE","quoteType":"EQUITY","currency":"GBp"}}]}}"#;
        assert_eq!(parse(abroad), Err(unknown()));
    }
}
