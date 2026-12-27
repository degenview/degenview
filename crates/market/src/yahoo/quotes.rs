//! Prices for a watchlist: `v7/finance/quote?symbols=A,B,…` answers every symbol it knows in one
//! request (an unknown one is left out) with the regular session's price and previous close and,
//! while that session is shut, the pre or post market price. Needs the crumb. Adapted from
//! yfinance-rs (MIT), see `NOTICE.md`.

use super::Yahoo;
use super::auth::Auth;
use super::wire::price as clean;
use super::wire::{LIST_STATUSES, QUOTE_URL, is_charted, is_symbol, json, listed_name};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::number as raw_number;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{
    ExtendedQuote, ExtendedSession, SourceQuote, VolumeKind,
};
use degenview_market_core::market::session;
use degenview_market_core::{DataSource, Timeframe};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl QuoteSource for Yahoo {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // Yahoo's short name for a pair is no market here: an answer under it is the pair's.
        let (short, asked): (Vec<&str>, Vec<&str>) = requests
            .iter()
            .map(|request| request.symbol.as_str())
            .filter(|symbol| is_symbol(symbol))
            .partition(|symbol| listed_name(symbol) != *symbol);
        let short = short.into_iter().map(str::to_uppercase);
        let symbols: Vec<String> = asked
            .into_iter()
            .map(crate::url::encode_component)
            .collect();
        if symbols.is_empty() {
            return Ok(Outcome {
                rejected: short.collect(),
                ..Outcome::default()
            }
            .into());
        }
        let url = format!("{QUOTE_URL}?symbols={}", symbols.join(","));
        let body = self.send(&url, Auth::Crumb, LIST_STATUSES)?;
        let (quotes, mut rejected) = parse(&body, self.clock.now_ms())?;
        rejected.extend(short);
        Ok(Outcome {
            quotes,
            rejected,
            ..Outcome::default()
        }
        .into())
    }
}

/// `{"quoteResponse":{"result":[{"symbol","regularMarketPrice","regularMarketPreviousClose",…}]}}`,
/// keyed by the symbol as Yahoo writes it, in capitals.
/// A symbol that is neither a listed index, future or currency pair nor a supported US stock or
/// ETF is left out of the prices and named among the ones refused.
fn parse(
    body: &str,
    now_ms: i64,
) -> Result<(HashMap<String, SourceQuote>, HashSet<String>), ProviderError> {
    let value = json(body)?;
    let results = value
        .pointer("/quoteResponse/result")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no quote result"))?;
    let mut quotes = HashMap::new();
    let mut rejected = HashSet::new();
    for entry in results {
        let Some(symbol) = entry.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let symbol = listed_name(symbol);
        let text = |name: &str| entry.get(name).and_then(Value::as_str);
        if !is_charted(
            symbol,
            text("exchange"),
            text("quoteType"),
            text("currency"),
        ) {
            rejected.insert(symbol.to_uppercase());
            continue;
        }
        let Some(price) =
            number(symbol, entry.get("regularMarketPrice")).filter(|price| *price > 0.0)
        else {
            continue;
        };
        let volume = raw_number(entry.get("regularMarketVolume"))
            // A day's figure, as a daily bar's.
            .filter(|_| DataSource::Yahoo.provides_volume(symbol, Timeframe::DAY_1));
        quotes.insert(
            symbol.to_uppercase(),
            SourceQuote {
                price,
                previous_day_price: number(symbol, entry.get("regularMarketPreviousClose"))
                    .filter(|close| *close > 0.0),
                volume_24h: volume,
                volume_kind: volume.map(|_| volume_kind(symbol)),
                timestamp_ms: seconds(entry.get("regularMarketTime")),
                // Only a stock on the New York session has a pre and post market.
                extended: (DataSource::Yahoo.has_extended_hours(symbol)
                    && !session::is_trading(now_ms))
                .then(|| extended_quote(symbol, entry, price))
                .flatten(),
                market_closed: false,
                trade_time_unknown: false,
                own: Vec::new(),
            },
        );
    }
    Ok((quotes, rejected))
}

/// A price of `symbol`'s entry, as traded (see `wire::price`).
fn number(symbol: &str, value: Option<&Value>) -> Option<f64> {
    raw_number(value).map(|value| clean(symbol, value))
}

fn seconds(value: Option<&Value>) -> Option<i64> {
    Some(value?.as_i64()? * 1000)
}

/// The pre or post market price of an entry, while it belongs to the break after the regular
/// session `regular_close` is the close of: the price whose time falls in the extended session it
/// is named for. Yahoo leaves a stale one in the entry through the next regular session.
fn extended_quote(symbol: &str, entry: &Value, regular_close: f64) -> Option<ExtendedQuote> {
    let regular_ms = seconds(entry.get("regularMarketTime"))?;
    let (price, timestamp_ms, named) = [
        ("postMarketPrice", "postMarketTime", ExtendedSession::Post),
        ("preMarketPrice", "preMarketTime", ExtendedSession::Pre),
    ]
    .into_iter()
    .filter_map(|(price, time, named)| {
        Some((
            number(symbol, entry.get(price)).filter(|price| *price > 0.0)?,
            seconds(entry.get(time))?,
            named,
        ))
    })
    .filter(|&(_, timestamp, named)| {
        let day = session::local_day(regular_ms);
        let in_session = match named {
            // Yahoo has no night: what it calls post market is that, however late in the
            // evening it is stamped.
            ExtendedSession::Post => {
                session::local_day(timestamp) == day && timestamp >= session::close_ms(day)
            }
            _ => session::extended_session(timestamp) == Some(named),
        };
        timestamp >= regular_ms && in_session
    })
    .max_by_key(|&(_, timestamp, _)| timestamp)?;
    Some(ExtendedQuote {
        session: named,
        price,
        timestamp_ms,
        regular_close,
        previous_close: number(symbol, entry.get("regularMarketPreviousClose"))
            .filter(|close| *close > 0.0),
        regular_close_ms: session::close_ms(session::local_day(regular_ms)),
    })
}

/// What the volume of `symbol` counts.
fn volume_kind(symbol: &str) -> VolumeKind {
    let yahoo = DataSource::Yahoo;
    if yahoo.contract(symbol).is_some() || yahoo.option(symbol).is_some() {
        VolumeKind::Contracts
    } else {
        VolumeKind::Shares
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_future_and_an_option_trade_in_contracts() {
        assert_eq!(volume_kind("AAPL"), VolumeKind::Shares);
        assert_eq!(volume_kind("GC=F"), VolumeKind::Contracts);
        assert_eq!(volume_kind("AAPL261218C00200000"), VolumeKind::Contracts);
    }
    use crate::ports::fakes::Rig;
    use crate::yahoo::tests::{QUOTES_AFTER_HOURS, venue};

    // 2026-11-16 12:00 UTC is 07:00 in New York: the session is shut.
    const SHUT: i64 = 1_794_830_400_000;
    // 2026-11-16 15:00 UTC is 10:00 in New York: it is open.
    const OPEN: i64 = SHUT + 3 * 3_600_000;

    #[test]
    fn a_price_comes_with_its_previous_close_and_volume_and_an_unknown_symbol_is_left_out() {
        let (quotes, rejected) = parse(QUOTES_AFTER_HOURS, OPEN).expect("quotes");
        assert!(rejected.is_empty());
        assert_eq!(quotes.len(), 1);
        let aapl = &quotes["AAPL"];
        assert_eq!(aapl.price, 190.5);
        assert_eq!(aapl.previous_day_price, Some(188.0));
        assert_eq!(aapl.volume_24h, Some(1_000_000.0));
        assert_eq!(aapl.volume_kind, Some(VolumeKind::Shares));
        // The market is open: Yahoo's extended price belongs to a break that is over.
        assert_eq!(aapl.extended, None);
    }

    #[test]
    fn a_pair_quoted_by_its_short_name_is_priced_as_the_pair_asked_for() {
        let body = r#"{"quoteResponse":{"result":[{"symbol":"JPY=X","quoteType":"CURRENCY",
            "currency":"JPY","regularMarketPrice":157.2}]}}"#;
        let (quotes, rejected) = parse(body, OPEN).expect("quotes");
        assert!(rejected.is_empty());
        assert_eq!(quotes["USDJPY=X"].price, 157.2);
    }

    #[test]
    fn a_listed_index_is_priced_with_no_pre_or_post_market() {
        let body = r#"{"quoteResponse":{"result":[{"symbol":"^RUT","exchange":"WCB",
        "quoteType":"INDEX","currency":"USD","regularMarketPrice":2778.697021484375,
        "regularMarketPreviousClose":2766.06,"regularMarketVolume":5674420000,
        "regularMarketTime":1794603600,"preMarketPrice":2800.0,"preMarketTime":1794826800}]}}"#;
        let (quotes, rejected) = parse(body, SHUT).expect("quotes");
        assert!(rejected.is_empty());
        let rut = &quotes["^RUT"];
        assert_eq!(rut.price, 2778.7);
        assert_eq!(rut.volume_24h, None);
        assert_eq!(rut.extended, None);
    }

    #[test]
    fn a_foreign_etf_quote_is_kept_without_us_extended_hours() {
        let body = r#"{"quoteResponse":{"result":[{"symbol":"DCAM.PA","exchange":"PAR",
        "quoteType":"ETF","currency":"EUR","regularMarketPrice":12.34,
        "regularMarketPreviousClose":12.2,"regularMarketVolume":3000,"regularMarketTime":1794603600}]}}"#;
        let (quotes, rejected) = parse(body, SHUT).expect("quotes");
        assert!(rejected.is_empty());
        assert_eq!(quotes["DCAM.PA"].price, 12.34);
        assert_eq!(quotes["DCAM.PA"].extended, None);
    }

    /// As Yahoo answered on 2026-12-27; a London share is priced in pence, which nothing here
    /// counts in, and stays refused.
    #[test]
    fn european_shares_are_priced_and_a_london_one_is_not() {
        let body = r#"{"quoteResponse":{"result":[
        {"symbol":"ASML.AS","exchange":"AMS","quoteType":"EQUITY","currency":"EUR",
        "regularMarketPrice":1271.8,"regularMarketPreviousClose":1262.2,
        "regularMarketTime":1798117207},
        {"symbol":"NESN.SW","exchange":"EBS","quoteType":"EQUITY","currency":"CHF",
        "regularMarketPrice":86.81,"regularMarketPreviousClose":85.91,
        "regularMarketTime":1798043504},
        {"symbol":"VOD.L","exchange":"LSE","quoteType":"EQUITY","currency":"GBp",
        "regularMarketPrice":100.5,"regularMarketTime":1798118204}]}}"#;
        let (quotes, rejected) = parse(body, SHUT).expect("quotes");
        assert_eq!(rejected, HashSet::from(["VOD.L".to_owned()]));
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes["ASML.AS"].price, 1271.8);
        assert_eq!(quotes["NESN.SW"].previous_day_price, Some(85.91));
        assert_eq!(quotes["NESN.SW"].timestamp_ms, Some(1_798_043_504_000));
    }

    /// Prices and times of the chart answers of 2026-12-27, in the shape of a quote.
    #[test]
    fn asian_markets_are_priced_in_their_own_currency_and_an_index_has_no_volume() {
        let body = r#"{"quoteResponse":{"result":[
        {"symbol":"2330.TW","exchange":"TAI","quoteType":"EQUITY","currency":"TWD",
        "regularMarketPrice":2120.0,"regularMarketPreviousClose":2065.0,
        "regularMarketVolume":14491244,"regularMarketTime":1798090206},
        {"symbol":"^N225","exchange":"OSA","quoteType":"INDEX","currency":"JPY",
        "regularMarketPrice":60245.04,"regularMarketPreviousClose":60615.39,
        "regularMarketVolume":66700000,"regularMarketTime":1798181103},
        {"symbol":"6488.TWO","exchange":"TWO","quoteType":"EQUITY","currency":"USD",
        "regularMarketPrice":524.0,"regularMarketTime":1798090205},
        {"symbol":"7203.T","exchange":"JPX","quoteType":"EQUITY","currency":"JPY",
        "regularMarketPrice":3540.0,"regularMarketTime":1798180200}]}}"#;
        let (quotes, rejected) = parse(body, SHUT).expect("quotes");
        let refused = ["6488.TWO", "7203.T"].map(str::to_owned);
        assert_eq!(rejected, HashSet::from(refused));
        assert_eq!(quotes["2330.TW"].price, 2120.0);
        assert_eq!(quotes["2330.TW"].volume_24h, Some(14_491_244.0));
        assert_eq!(quotes["^N225"].previous_day_price, Some(60_615.39));
        assert_eq!(quotes["^N225"].volume_24h, None);
    }

    #[test]
    fn a_foreign_etfs_post_market_fields_are_not_read_on_the_us_clock() {
        // 1794603600 is 16:00 New York on 2026-11-13; 1794607200 an hour later, a US post market.
        let body = r#"{"quoteResponse":{"result":[{"symbol":"DCAM.PA","exchange":"PAR",
        "quoteType":"ETF","currency":"EUR","regularMarketPrice":12.34,
        "regularMarketPreviousClose":12.2,"regularMarketTime":1794603600,
        "postMarketPrice":12.5,"postMarketTime":1794607200}]}}"#;
        let (quotes, _) = parse(body, SHUT).expect("quotes");
        assert_eq!(quotes["DCAM.PA"].extended, None);
    }

    #[test]
    fn a_shut_market_shows_the_extended_price_of_the_break_it_was_traded_in() {
        let (quotes, _) = parse(QUOTES_AFTER_HOURS, SHUT).expect("quotes");
        let extended = quotes["AAPL"].extended.expect("extended");
        assert_eq!(extended.session, ExtendedSession::Pre);
        assert_eq!(extended.price, 192.0);
        assert_eq!(extended.regular_close, 190.5);
        assert_eq!(extended.previous_close, Some(188.0));
    }

    #[test]
    fn a_post_price_stamped_just_after_eight_is_still_the_post_market() {
        // Monday 16 November 2026: closed at 16:00 New York, traded last at 20:00:01.
        let entry = serde_json::json!({
            "regularMarketTime": 1_794_862_800_i64,
            "postMarketPrice": 191.0,
            "postMarketTime": 1_794_877_201_i64,
        });
        let extended = extended_quote("AAPL", &entry, 190.5).expect("extended");
        assert_eq!(extended.session, ExtendedSession::Post);
        assert_eq!(extended.price, 191.0);
    }

    #[test]
    fn a_batch_is_one_request_naming_every_symbol_and_asking_for_the_crumb() {
        let rig = Rig::new();
        rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
        rig.http
            .on_raw("fc.yahoo.com", 404, "", &["A3=cookie; Path=/"]);
        rig.http.on("getcrumb", "crumb1");
        rig.http.on("/v7/finance/quote?", QUOTES_AFTER_HOURS);
        let requests = [
            QuoteRequest::plain(DataSource::Yahoo, "aapl"),
            QuoteRequest::plain(DataSource::Yahoo, "BRK-B"),
        ];
        let fetched = venue(&rig)
            .fetch_quotes(Market::Spot, &requests)
            .expect("quotes");
        assert_eq!(fetched.outcome.quotes.len(), 1);
        let urls = rig.http.urls();
        assert_eq!(
            urls[0],
            "https://query1.finance.yahoo.com/v7/finance/quote?symbols=AAPL,BRK-B"
        );
        assert_eq!(
            urls.last().unwrap(),
            "https://query1.finance.yahoo.com/v7/finance/quote?symbols=AAPL,BRK-B&crumb=crumb1"
        );
    }
}
