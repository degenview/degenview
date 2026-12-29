//! Option chains, from two places. The trading API's `v2/options/contracts` lists every contract
//! on a stock (`{"option_contracts":[{"symbol","multiplier","open_interest",…}],
//! "next_page_token"}`, figures written as strings); the data API's
//! `v1beta1/options/snapshots/{underlying}` says what one date's contracts last traded and are
//! quoted at (`{"snapshots":{symbol:{"latestTrade","latestQuote","impliedVolatility",
//! "dailyBar",…}},"next_page_token"}`).
//!
//! Figures come from the `indicative` feed, which every account has: its trades are 15 minutes
//! late and its quotes are derived, not OPRA's own. Real-time OPRA needs a paid plan and a signed
//! agreement, which the share plan the app looks up says nothing of.

use super::Alpaca;
use super::wire::{MARKET_STATUSES, bars_statuses};
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Pace, Request, Retry};
use crate::url::encode_component;
use crate::venue::options::{OptionChain, OptionChains, OptionQuote};
use crate::venue::quotes::QuoteRequest;
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::lock::lock;
use degenview_market_core::market::feed::AlpacaFeed;
use degenview_market_core::market::option::{self, Right};
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use degenview_market_core::market::session;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

const CONTRACTS_URL: &str = "https://paper-api.alpaca.markets/v2/options/contracts";
pub(super) const SNAPSHOTS_URL: &str = "https://data.alpaca.markets/v1beta1/options/snapshots";
const FEED: &str = "indicative";
/// What the statuses of the contract list mean: a 422 names a stock Alpaca does not know (measured
/// 2026-12-08), where one it lists no options for is an empty list.
const LIST_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (422, ErrorKind::UnknownSymbol),
];
const DAY_MS: i64 = 86_400_000;
/// The most contracts one page of the list holds, and snapshots one page of a chain.
const CONTRACT_PAGE: usize = 10_000;
const SNAPSHOT_PAGE: usize = 1_000;
/// The most contracts one request for quotes names.
const QUOTED_AT_ONCE: usize = 100;
/// How far ahead contracts are asked for: past the longest dated ones (about three years).
const AHEAD_DAYS: i64 = 5 * 366;
/// How long a stock's list of contracts is used before it is asked again: contracts are added
/// and expire by the day, and each date opened would otherwise download all of them.
const LIST_HOLD_MS: i64 = 10 * 60_000;

/// One contract of a stock's list.
#[derive(Clone, Debug)]
pub(super) struct Listed {
    symbol: String,
    expiry_day: i64,
    right: Right,
    strike: f64,
    open_interest: Option<u64>,
}

/// A stock's contracts, and when they were asked for.
pub(super) type HeldContracts = HashMap<String, (i64, Arc<Vec<Listed>>)>;

impl OptionChains for Alpaca {
    fn fetch_option_chain(
        &self,
        underlying: &str,
        expiry: Option<i64>,
    ) -> Result<OptionChain, ProviderError> {
        let underlying = underlying.trim().to_uppercase();
        // Letters, digits and the dot of a share class: what goes into an address as it is.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '.';
        if underlying.is_empty() || !underlying.chars().all(plain) {
            return Err(ProviderError::new(
                DataSource::Alpaca,
                ErrorKind::UnknownSymbol,
            ));
        }
        let contracts = self.contracts(&underlying)?;
        let mut expiries: Vec<i64> = contracts.iter().map(|listed| listed.expiry_day).collect();
        expiries.sort_unstable();
        expiries.dedup();
        let Some(day) = expiry.or_else(|| expiries.first().copied()) else {
            return Ok(OptionChain {
                underlying,
                ..OptionChain::default()
            });
        };
        let snapshots = self.chain_snapshots(&underlying, day)?;
        // The price only places the highlight and the wash, so a chain is shown without it.
        let price = self.share_price(&underlying);
        // A daily bar is a contract's newest, however old: only the latest session's counts as
        // today's volume.
        let session_day = snapshots.values().filter_map(daily_bar_day).max();
        let side = |right: Right| {
            let mut quotes: Vec<OptionQuote> = contracts
                .iter()
                .filter(|listed| listed.expiry_day == day && listed.right == right)
                .map(|listed| {
                    let snapshot = snapshots.get(&listed.symbol);
                    chain_quote(listed, snapshot, session_day, price)
                })
                .collect();
            quotes.sort_by(|a, b| a.strike.total_cmp(&b.strike));
            quotes
        };
        Ok(OptionChain {
            calls: side(Right::Call),
            puts: side(Right::Put),
            underlying,
            underlying_price: price,
            expiries,
            expiry: Some(day),
        })
    }
}

impl Alpaca {
    /// One signed request. `waits` holds it until the minute's budget has room, for the pages
    /// after a first: a refused one would lose the pages already read.
    fn get(
        &self,
        url: &str,
        statuses: Statuses,
        retry: Retry,
        waits: bool,
    ) -> Result<Value, ProviderError> {
        let auth = self.auth()?;
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(url)
                .headers(&auth.headers())
                .max_body_bytes(32 * 1024 * 1024)
                .statuses(statuses)
                .retry(retry)
                .paced(Pace::Alpaca { waits }),
        )?;
        json(DataSource::Alpaca, &body)
    }

    /// Every contract on `underlying` that has not expired.
    fn contracts(&self, underlying: &str) -> Result<Arc<Vec<Listed>>, ProviderError> {
        // With no keys saved, a held list must not make the chain seem available.
        self.auth()?;
        let now = self.clock.now_ms();
        if let Some((asked, held)) = lock(&self.contracts).get(underlying)
            && (0..LIST_HOLD_MS).contains(&(now - asked))
        {
            return Ok(held.clone());
        }
        let today = session::local_day(now);
        let first = format!(
            "{CONTRACTS_URL}?underlying_symbols={underlying}&expiration_date_gte={}\
             &expiration_date_lte={}&limit={CONTRACT_PAGE}",
            date(today),
            date(today + AHEAD_DAYS),
        );
        let mut contracts = Vec::new();
        let mut url = first.clone();
        loop {
            let waits = url != first;
            let page = self.get(&url, LIST_STATUSES, Retry::Transient, waits)?;
            let entries = page
                .get("option_contracts")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ProviderError::malformed(DataSource::Alpaca, "no option contracts")
                })?;
            contracts.extend(entries.iter().filter_map(listed));
            let Some(token) = next_page(&page) else {
                break;
            };
            url = format!("{first}&page_token={}", encode_component(token));
        }
        let contracts = Arc::new(contracts);
        lock(&self.contracts).insert(underlying.to_owned(), (now, contracts.clone()));
        Ok(contracts)
    }

    /// What the contracts on `underlying` that expire on `day` last did, by symbol.
    fn chain_snapshots(
        &self,
        underlying: &str,
        day: i64,
    ) -> Result<Map<String, Value>, ProviderError> {
        let first = format!(
            "{SNAPSHOTS_URL}/{underlying}?feed={FEED}&expiration_date={}&limit={SNAPSHOT_PAGE}",
            date(day)
        );
        let mut snapshots = Map::new();
        let mut url = first.clone();
        loop {
            let waits = url != first;
            let mut page = self.get(&url, MARKET_STATUSES, Retry::Transient, waits)?;
            let token = next_page(&page).map(str::to_owned);
            if let Some(Value::Object(held)) = page.get_mut("snapshots").map(Value::take) {
                snapshots.extend(held);
            }
            let Some(token) = token else {
                return Ok(snapshots);
            };
            url = format!("{first}&page_token={}", encode_component(&token));
        }
    }

    /// The last price of the share the contracts are on.
    fn share_price(&self, ticker: &str) -> Option<f64> {
        let paid = self
            .signed_in()
            .is_ok_and(|(auth, stamp)| self.plan(&auth, stamp).is_paid());
        let feed = if paid { "sip" } else { "iex" };
        let url = format!("{}/snapshots?symbols={ticker}&feed={feed}", super::BARS_URL);
        let statuses = if paid {
            bars_statuses(AlpacaFeed::Sip)
        } else {
            MARKET_STATUSES
        };
        let value = self
            .get(&url, statuses, Retry::Transient, false)
            // The paid plan has lapsed: the next request asks which it is.
            .inspect_err(|error| {
                if error.kind == ErrorKind::NotInPlan {
                    self.forget_plan();
                }
            })
            .ok()?;
        let snapshot = value.get(ticker)?;
        number(snapshot.pointer("/latestTrade/p"))
            .or_else(|| number(snapshot.pointer("/dailyBar/c")))
            .filter(|price| *price > 0.0)
    }

    /// Watchlist prices of option contracts, a hundred to a request.
    pub(super) fn option_quotes(
        &self,
        requests: &[&QuoteRequest],
    ) -> Result<HashMap<String, SourceQuote>, ProviderError> {
        let mut quotes = HashMap::new();
        for batch in requests.chunks(QUOTED_AT_ONCE) {
            let symbols = batch
                .iter()
                .map(|request| request.symbol.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let url = format!("{SNAPSHOTS_URL}?symbols={symbols}&feed={FEED}");
            // The caller owns backoff, as for shares: a refused round is not asked again.
            let value = self.get(&url, MARKET_STATUSES, Retry::Never, false)?;
            for request in batch {
                let symbol = request.symbol.as_str();
                if let Some(quote) = value
                    .get("snapshots")
                    .and_then(|snapshots| snapshots.get(symbol))
                    .and_then(contract_quote)
                {
                    quotes.insert(symbol.to_owned(), quote);
                }
            }
        }
        Ok(quotes)
    }
}

/// A day since 1970-01-01 as `2026-12-18`.
fn date(day: i64) -> String {
    let mut text = iso8601(day * DAY_MS);
    text.truncate(10);
    text
}

fn next_page(page: &Value) -> Option<&str> {
    page.get("next_page_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
}

/// A contract of the list; `None` for one that cannot be charted or is not on a hundred shares
/// (adjusted after a split or merger), which the app would value wrongly.
fn listed(entry: &Value) -> Option<Listed> {
    let symbol = entry.get("symbol")?.as_str()?;
    let read = option::parse(symbol)?;
    let multiplier = number(entry.get("multiplier")).unwrap_or(option::MULTIPLIER);
    if multiplier != option::MULTIPLIER || read.root.ends_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(Listed {
        symbol: symbol.to_uppercase(),
        expiry_day: read.expiry_day,
        right: read.right,
        strike: read.strike(),
        open_interest: number(entry.get("open_interest")).map(|count| count as u64),
    })
}

/// The New York day of a snapshot's daily bar.
fn daily_bar_day(snapshot: &Value) -> Option<i64> {
    time(snapshot.get("dailyBar")).map(session::local_day)
}

fn time(entry: Option<&Value>) -> Option<i64> {
    entry?.get("t")?.as_str().and_then(parse_iso8601)
}

/// A price above zero at `pointer`: Alpaca writes `0` for a side nobody is on.
fn price(snapshot: Option<&Value>, pointer: &str) -> Option<f64> {
    number(snapshot?.pointer(pointer)).filter(|price| *price > 0.0)
}

fn chain_quote(
    listed: &Listed,
    snapshot: Option<&Value>,
    session_day: Option<i64>,
    underlying: Option<f64>,
) -> OptionQuote {
    let traded_today = snapshot.and_then(daily_bar_day) == session_day;
    OptionQuote {
        symbol: listed.symbol.clone(),
        strike: listed.strike,
        last: price(snapshot, "/latestTrade/p"),
        bid: price(snapshot, "/latestQuote/bp"),
        ask: price(snapshot, "/latestQuote/ap"),
        volume: snapshot
            .filter(|_| traded_today)
            .and_then(|snapshot| snapshot.pointer("/dailyBar/v"))
            .and_then(Value::as_u64),
        open_interest: listed.open_interest,
        implied_volatility: price(snapshot, "/impliedVolatility"),
        in_the_money: underlying.is_some_and(|at| match listed.right {
            Right::Call => listed.strike < at,
            Right::Put => listed.strike > at,
        }),
    }
}

/// A contract's watchlist price: the last trade, else the newest daily close, measured from the
/// daily close before the day of that price.
fn contract_quote(snapshot: &Value) -> Option<SourceQuote> {
    let bid = price(Some(snapshot), "/latestQuote/bp");
    let ask = price(Some(snapshot), "/latestQuote/ap");
    let trade_ms = time(snapshot.get("latestTrade"));
    let (price, priced_ms) = price(Some(snapshot), "/latestTrade/p")
        .map(|last| (last, trade_ms))
        .or_else(|| {
            price(Some(snapshot), "/dailyBar/c")
                .map(|close| (close, time(snapshot.get("dailyBar"))))
        })?;
    let day = priced_ms.map(session::local_day);
    let volume = number(snapshot.pointer("/dailyBar/v"))
        .filter(|_| daily_bar_day(snapshot) == day && day.is_some());
    Some(SourceQuote {
        price,
        previous_day_price: priced_ms.and_then(|ms| super::quotes::close_before(snapshot, ms)),
        bid,
        ask,
        volume_24h: volume,
        volume_kind: volume.map(|_| VolumeKind::Contracts),
        timestamp_ms: trade_ms,
        extended: None,
        market_closed: false,
        trade_time_unknown: false,
        own: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::{KEY_HEADERS, headers_of, venue};
    use crate::ports::fakes::Rig;

    // The clock of the fakes stands at noon on 2026-11-16, 07:00 in New York.
    const CONTRACTS: &str = r#"{"option_contracts":[
        {"symbol":"AAPL261218C00210000","multiplier":"100","open_interest":"40"},
        {"symbol":"AAPL261218C00200000","multiplier":"100","open_interest":"5400"},
        {"symbol":"AAPL261218P00200000","multiplier":"100"},
        {"symbol":"AAPL270115C00200000","multiplier":"100"},
        {"symbol":"AAPL1261218C00200000","multiplier":"100"},
        {"symbol":"AAPL261218C00220000","multiplier":"10"}
    ],"next_page_token":null}"#;
    const SNAPSHOTS: &str = r#"{"snapshots":{
        "AAPL261218C00200000":{"latestTrade":{"p":4.35,"t":"2026-11-13T20:00:00Z"},
            "latestQuote":{"bp":4.3,"ap":4.4},"impliedVolatility":0.25,
            "dailyBar":{"c":4.35,"v":1200,"t":"2026-11-13T05:00:00Z"},
            "prevDailyBar":{"c":4.0,"t":"2026-11-12T05:00:00Z"}},
        "AAPL261218C00210000":{"latestTrade":{"p":1.2,"t":"2026-11-10T20:00:00Z"},
            "latestQuote":{"bp":0,"ap":0},
            "dailyBar":{"c":1.2,"v":7,"t":"2026-11-10T05:00:00Z"}}
    },"next_page_token":null}"#;
    const SHARE: &str = r#"{"AAPL":{"latestTrade":{"p":201.5,"t":"2026-11-13T20:00:00Z"}}}"#;

    fn rig() -> Rig {
        let rig = Rig::new();
        rig.http
            .on("/v2/options/contracts?", CONTRACTS)
            .on("/v1beta1/options/snapshots", SNAPSHOTS)
            .on("/v2/stocks/snapshots?", SHARE);
        rig
    }

    #[test]
    fn a_chain_joins_the_listed_contracts_with_what_they_last_did() {
        let rig = rig();
        let chain = venue(&rig).fetch_option_chain("aapl", None).expect("chain");
        assert_eq!(chain.underlying, "AAPL");
        assert_eq!(chain.underlying_price, Some(201.5));
        assert_eq!(
            chain
                .expiries
                .iter()
                .map(|&day| date(day))
                .collect::<Vec<_>>(),
            ["2026-12-18", "2027-01-15"]
        );
        assert_eq!(chain.expiry, Some(chain.expiries[0]));
        // The adjusted contract and the one on ten shares are left out.
        let strikes: Vec<f64> = chain.calls.iter().map(|call| call.strike).collect();
        assert_eq!(strikes, [200.0, 210.0]);
        let at = &chain.calls[0];
        assert_eq!(
            (at.last, at.bid, at.ask),
            (Some(4.35), Some(4.3), Some(4.4))
        );
        assert_eq!((at.volume, at.open_interest), (Some(1200), Some(5400)));
        assert_eq!(at.implied_volatility, Some(0.25));
        assert!(at.in_the_money);
        let out = &chain.calls[1];
        assert_eq!((out.bid, out.ask), (None, None), "nobody quotes it");
        assert_eq!(out.volume, None, "its bar is of an older session");
        assert!(!out.in_the_money);
        // Listed but with no snapshot: a row of dashes, not a missing strike.
        assert_eq!(chain.puts.len(), 1);
        assert_eq!((chain.puts[0].last, chain.puts[0].volume), (None, None));
    }

    #[test]
    fn the_list_is_asked_for_once_while_dates_are_opened_and_every_request_is_signed() {
        let rig = rig();
        // A reply is used once: the second date's.
        rig.http
            .on("/v1beta1/options/snapshots", SNAPSHOTS)
            .on("/v2/stocks/snapshots?", SHARE);
        let alpaca = venue(&rig);
        let first = alpaca.fetch_option_chain("AAPL", None).expect("chain");
        alpaca
            .fetch_option_chain("AAPL", Some(first.expiries[1]))
            .expect("a later date");
        let sent = rig.http.sent();
        let urls: Vec<&str> = sent.iter().map(|sent| sent.url.as_str()).collect();
        assert_eq!(
            urls.iter()
                .filter(|url| url.contains("/options/contracts"))
                .copied()
                .collect::<Vec<_>>(),
            [
                "https://paper-api.alpaca.markets/v2/options/contracts?underlying_symbols=AAPL\
                 &expiration_date_gte=2026-11-16&expiration_date_lte=2031-11-20&limit=10000"
            ]
        );
        assert!(urls.contains(
            &"https://data.alpaca.markets/v1beta1/options/snapshots/AAPL?feed=indicative\
              &expiration_date=2027-01-15&limit=1000"
        ));
        assert!(sent.iter().all(|sent| headers_of(sent) == KEY_HEADERS));
    }

    #[test]
    fn a_stock_with_no_contracts_has_no_dates_and_without_keys_nothing_is_asked() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/options/contracts?",
            r#"{"option_contracts":[],"next_page_token":null}"#,
        );
        let chain = venue(&rig).fetch_option_chain("XYZ", None).expect("chain");
        assert!(chain.expiries.is_empty() && chain.expiry.is_none() && chain.calls.is_empty());
        assert_eq!(rig.http.urls().len(), 1);

        let bare = Rig::new();
        let none = Alpaca::new(&bare.context()).fetch_option_chain("AAPL", None);
        assert_eq!(none.unwrap_err().kind, ErrorKind::MissingKey);
        assert!(bare.http.urls().is_empty());
    }

    #[test]
    fn a_stock_alpaca_does_not_know_is_an_unknown_symbol() {
        let rig = Rig::new();
        rig.http.on_raw("/v2/options/contracts?", 422, "", &[]);
        let none = venue(&rig).fetch_option_chain("ZZZZQ", None);
        assert_eq!(none.unwrap_err().kind, ErrorKind::UnknownSymbol);
    }

    #[test]
    fn only_the_pages_after_a_first_wait_for_room_in_the_budget() {
        let rig = Rig::new();
        // The fake gives the first route that matches, so the token's comes first.
        rig.http
            .on(
                "page_token=two",
                r#"{"option_contracts":[],"next_page_token":null}"#,
            )
            .on(
                "/v2/options/contracts?",
                r#"{"option_contracts":[],"next_page_token":"two"}"#,
            );
        venue(&rig).fetch_option_chain("XYZ", None).expect("chain");
        let paces: Vec<_> = rig.http.sent().iter().map(|sent| sent.pace).collect();
        assert_eq!(
            paces,
            [
                Some(Pace::Alpaca { waits: false }),
                Some(Pace::Alpaca { waits: true }),
            ]
        );
    }

    #[test]
    fn a_share_price_refused_on_the_paid_plan_asks_about_the_plan_again() {
        let rig = Rig::new();
        rig.http
            .fail(
                "symbols=MSFT&feed=sip",
                crate::ports::http::Error::Status(403),
            )
            .fail(
                "symbols=AAPL&feed=sip",
                crate::ports::http::Error::Status(403),
            )
            .on("symbols=MSFT&feed=iex", SHARE);
        let alpaca = venue(&rig);
        alpaca.assume_plan(degenview_market_core::market::feed::AlpacaPlan::AlgoTraderPlus);
        assert_eq!(alpaca.share_price("MSFT"), None);
        alpaca.share_price("MSFT");
        let urls = rig.http.urls();
        assert!(urls.last().unwrap().contains("feed=iex"), "{urls:?}");
    }

    #[test]
    fn a_contracts_price_is_its_last_trade_measured_from_the_day_before() {
        let value: Value = serde_json::from_str(SNAPSHOTS).expect("json");
        let quote = contract_quote(&value["snapshots"]["AAPL261218C00200000"]).expect("a quote");
        assert_eq!((quote.price, quote.previous_day_price), (4.35, Some(4.0)));
        assert_eq!((quote.bid, quote.ask), (Some(4.3), Some(4.4)));
        assert_eq!(quote.volume_24h, Some(1200.0));
        assert_eq!(quote.volume_kind, Some(VolumeKind::Contracts));
        let untraded = contract_quote(&value["snapshots"]["AAPL261218C00210000"]).expect("a quote");
        assert_eq!(
            (untraded.bid, untraded.ask),
            (None, None),
            "zero sides are no quote"
        );
    }
}
