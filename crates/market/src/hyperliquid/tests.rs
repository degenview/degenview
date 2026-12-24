//! The venue over recorded answers: what it asks and what it makes of what comes back.

use super::Hyperliquid;
use super::wire::INFO_URL;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{Cut, SearchResult, SymbolSearch};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};

const HOUR_MS: i64 = 3_600_000;

fn venue(rig: &Rig) -> Hyperliquid {
    Hyperliquid::new(&rig.context())
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Hyperliquid, text)
}

/// `count` hourly rows that end an hour before noon.
fn rows(count: i64) -> String {
    let rows: Vec<Value> = (1..=count)
        .rev()
        .map(|back| {
            json!({"t": Rig::NOON - back * HOUR_MS, "s": "BTC", "i": "1h",
                "o": "2.0", "h": "3.0", "l": "1.0", "c": "2.5", "v": "4.0"})
        })
        .collect();
    Value::Array(rows).to_string()
}

fn queries(rig: &Rig) -> Vec<Value> {
    rig.http
        .sent()
        .iter()
        .map(|sent| {
            assert_eq!(sent.url, INFO_URL);
            serde_json::from_str(sent.body.as_deref().expect("a POST")).expect("JSON")
        })
        .collect()
}

#[test]
fn a_chart_is_one_window_named_by_the_listed_name() {
    let rig = Rig::new();
    rig.http.on("/info", &rows(10));
    let name = symbol("kPEPE");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&name, Timeframe::HOUR_1, 10))
        .expect("candles");
    assert_eq!(candles.len(), 10);
    assert_eq!(candles[9].open_time, Rig::NOON - HOUR_MS);
    assert_eq!(candles[9].close_time, Rig::NOON - 1);
    assert_eq!(candles[9].close, 2.5);
    let sent = queries(&rig);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "candleSnapshot");
    assert_eq!(sent[0]["req"]["coin"], "kPEPE");
    assert_eq!(sent[0]["req"]["interval"], "1h");
    // One candle past the last wanted, which opens by noon.
    assert_eq!(sent[0]["req"]["endTime"], Rig::NOON + HOUR_MS);
}

/// Old candles are answered only once `endTime` is past their close, newer ones as soon as it
/// reaches their open: the window reaches past the close and drops what opens at the cursor.
#[test]
fn an_older_page_reaches_past_the_close_of_the_candle_before_its_cursor() {
    let rig = Rig::new();
    // Hours up to the one that opens at the cursor, which the exchange answers too.
    rig.http.on("/info", &rows(5));
    let name = symbol("BTC");
    let cursor = Rig::NOON - HOUR_MS;
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &name,
            Timeframe::HOUR_1,
            0,
            cursor,
            4,
        ))
        .expect("candles");
    let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
    assert_eq!(opens, [5, 4, 3, 2].map(|back| Rig::NOON - back * HOUR_MS));
    let sent = queries(&rig);
    assert_eq!(sent.len(), 1, "four before the cursor is a full page");
    assert_eq!(sent[0]["req"]["endTime"], cursor + HOUR_MS - 1);
}

#[test]
fn a_short_refresh_never_asks_for_the_whole_history() {
    let rig = Rig::new();
    rig.http.on("/info", "[]").on("/info", "[]");
    let name = symbol("BTC");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&name, Timeframe::HOUR_1, 4))
        .expect("a quiet market");
    assert!(candles.is_empty());
    let starts = window_starts(&rig);
    assert_eq!(
        starts.len(),
        2,
        "an empty window looks a little further once"
    );
    assert!(starts[1] > 0 && starts[1] < starts[0], "{starts:?}");
}

/// A script on the weeks of an index asks for them from where the index's history begins.
#[test]
fn a_range_that_starts_before_1970_is_asked_from_1970() {
    const DAY_MS: i64 = 24 * HOUR_MS;
    let rig = Rig::new();
    // The span of the candles wanted, and then everything there is.
    rig.http.on("/info", &rows(5));
    rig.http.on("/info", &rows(5));
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol("BTC"),
            Timeframe::DAY_1,
            -15_000 * DAY_MS,
            Rig::NOON,
            60_000,
        ))
        .expect("Hyperliquid is asked for times it takes");
    assert!(!candles.is_empty());
    let starts: Vec<i64> = queries(&rig)
        .iter()
        .map(|query| query["req"]["startTime"].as_i64().expect("a time"))
        .collect();
    assert_eq!(starts.len(), 2);
    assert!(starts[0] > 0, "{starts:?}");
    assert_eq!(starts[1], 0);
}

/// A request weighs one more for every sixty candles it answers, and a chart asks for its newest
/// ones over and over.
#[test]
fn a_refresh_asks_for_a_window_of_a_few_bars() {
    let rig = Rig::new();
    rig.http.on("/info", &rows(4));
    let name = symbol("BTC");
    venue(&rig)
        .fetch_candles(&CandleRequest::latest(&name, Timeframe::MINUTE_1, 4))
        .expect("candles");
    let request = queries(&rig).remove(0);
    let at = |key: &str| request["req"][key].as_i64().expect(key);
    let bars = (at("endTime") - at("startTime")) / Timeframe::MINUTE_1.nominal_ms();
    assert!((4..60).contains(&bars), "{bars} bars");
}

fn window_starts(rig: &Rig) -> Vec<i64> {
    queries(rig)
        .iter()
        .map(|query| query["req"]["startTime"].as_i64().unwrap())
        .collect()
}

#[test]
fn a_window_with_too_few_asks_for_everything_and_remembers_a_thin_market() {
    let rig = Rig::new();
    rig.http
        .on("/info", &rows(3))
        .on("/info", &rows(3))
        .on("/info", &rows(3));
    let venue = venue(&rig);
    let name = symbol("@107");
    let request = CandleRequest::latest(&name, Timeframe::HOUR_1, 100);
    assert_eq!(venue.fetch_candles(&request).unwrap().len(), 3);
    assert_eq!(venue.fetch_candles(&request).unwrap().len(), 3);
    let starts = window_starts(&rig);
    assert_eq!(starts.len(), 3);
    assert!(starts[0] > 0);
    assert_eq!(&starts[1..], [0, 0]);
}

#[test]
fn an_unlisted_name_is_unknown_and_another_500_is_not() {
    let rig = Rig::new();
    rig.http
        .on_raw("/info", 500, "null", &[])
        .on_raw("/info", 500, "oops", &[])
        .on_raw("/info", 429, "null", &[]);
    let venue = venue(&rig);
    let name = symbol("NOPE");
    let request = CandleRequest::latest(&name, Timeframe::HOUR_1, 4);
    let unknown = venue.fetch_candles(&request).unwrap_err();
    assert_eq!(unknown.kind, ErrorKind::UnknownSymbol);
    assert_eq!(
        unknown.venue,
        Listing::new(DataSource::Hyperliquid, Market::Perpetual)
    );
    let outage = venue.fetch_candles(&request).unwrap_err();
    assert!(outage.is_transient(), "{outage:?}");
    assert!(venue.fetch_candles(&request).unwrap_err().is_rate_limited());
}

fn list(rig: &Rig) {
    rig.http
        .on(
            "/info",
            r#"{"universe":[{"name":"BTC"},{"name":"kPEPE"},{"name":"PAXG"},{"name":"MATIC","isDelisted":true}]}"#,
        )
        .on("/info", r#"[null,{"name":"xyz"}]"#)
        .on(
            "/info",
            r#"{"universe":[{"name":"xyz:SP500"},{"name":"xyz:XYZ100"},{"name":"xyz:GOLD"}]}"#,
        )
        .on(
            "/info",
            r#"{"tokens":[{"index":150,"name":"HYPE"},{"index":0,"name":"USDC"},{"index":1,"name":"PURR"}],
                "universe":[{"name":"@107","tokens":[150,0]},{"name":"PURR/USDC","tokens":[1,0]}]}"#,
        );
}

fn found(venue: &Hyperliquid, query: &str) -> Vec<SearchResult> {
    venue.search_tickers(query).expect("search").hits
}

fn ids(hits: &[SearchResult]) -> Vec<&str> {
    hits.iter().map(|hit| hit.full_symbol.as_str()).collect()
}

#[test]
fn the_list_is_every_dex_and_the_spot_pairs_downloaded_once() {
    let rig = Rig::new();
    list(&rig);
    let venue = venue(&rig);
    assert_eq!(ids(&found(&venue, "btc")), ["BTC"]);
    assert_eq!(ids(&found(&venue, "S&P 500")), ["xyz:SP500"]);
    assert_eq!(ids(&found(&venue, "nasdaq")), ["xyz:XYZ100"]);
    assert_eq!(ids(&found(&venue, "xyz sp500")), ["xyz:SP500"]);
    for gold in ["gold", "XAU", "XAUUSD"] {
        let mut hits = found(&venue, gold);
        hits.sort_by(|a, b| a.full_symbol.cmp(&b.full_symbol));
        assert_eq!(ids(&hits), ["PAXG", "xyz:GOLD"], "{gold}");
    }
    assert!(found(&venue, "matic").is_empty());
    assert_eq!(
        queries(&rig),
        [
            json!({"type": "meta"}),
            json!({"type": "perpDexs"}),
            json!({"type": "meta", "dex": "xyz"}),
            json!({"type": "spotMeta"}),
        ]
    );
}

#[test]
fn a_numbered_pair_is_shown_by_its_tokens_and_told_from_a_perpetual() {
    let rig = Rig::new();
    list(&rig);
    let venue = venue(&rig);
    let spot = found(&venue, "hype");
    assert_eq!(spot[0].symbol, "HYPE/USDC");
    assert_eq!(spot[0].full_symbol, "@107");
    assert_eq!(spot[0].quote.as_deref(), Some("USDC"));
    assert_eq!(spot[0].market(), Market::Spot);

    let index = &found(&venue, "spx")[0];
    assert_eq!(index.ticker(), "xyz:SP500");
    assert_eq!(index.company(), Some("S&P 500 (SPX)"));
    assert_eq!(index.base_asset(), "SP500");
    assert_eq!(index.market(), Market::Perpetual);
    assert_eq!(
        venue.search_tickers("btc").unwrap().cut,
        Cut::OfEachMarket(20)
    );
}

#[test]
fn a_list_missing_a_dex_is_no_list() {
    let rig = Rig::new();
    rig.http
        .on("/info", r#"{"universe":[{"name":"BTC"}]}"#)
        .on("/info", r#"[null,{"name":"xyz"}]"#)
        .on_raw("/info", 500, "oops", &[]);
    assert!(venue(&rig).search_tickers("btc").is_err());
}

const PERPS: &str = r#"[{"universe":[{"name":"BTC"},{"name":"ETH"}]},
    [{"prevDayPx":"62264.0","dayNtlVlm":"5620137934.1","markPx":"58414.0"},
     {"prevDayPx":"1600.0","dayNtlVlm":"1.0","markPx":"0"}]]"#;

#[test]
fn prices_are_asked_per_dex_and_a_dex_that_fails_fails_only_its_markets() {
    let rig = Rig::new();
    rig.http
        .on("/info", PERPS)
        .on_raw("/info", 500, "null", &[]);
    let requests =
        ["BTC", "ETH", "xyz:SP500"].map(|id| QuoteRequest::plain(DataSource::Hyperliquid, id));
    let outcome = venue(&rig)
        .fetch_quotes(Market::Perpetual, &requests)
        .expect("a round")
        .outcome;
    assert_eq!(
        outcome.quotes.len(),
        1,
        "a market with no price is left out"
    );
    assert_eq!(outcome.quotes["BTC"].price, 58_414.0);
    assert_eq!(outcome.quotes["BTC"].previous_day_price, Some(62_264.0));
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].0, ["xyz:SP500"]);
    assert!(outcome.rejected.is_empty());
    assert_eq!(
        queries(&rig),
        [
            json!({"type": "metaAndAssetCtxs"}),
            json!({"type": "metaAndAssetCtxs", "dex": "xyz"}),
        ]
    );
}

#[test]
fn a_market_the_whole_list_lacks_is_unknown_and_an_empty_list_names_none() {
    let rig = Rig::new();
    rig.http
        .on("/info", PERPS)
        .on("/info", r#"[{"universe":[]},[]]"#);
    let venue = venue(&rig);
    let requests =
        ["BTC", "ETH", "NOPE"].map(|id| QuoteRequest::plain(DataSource::Hyperliquid, id));
    let fetch = || {
        venue
            .fetch_quotes(Market::Perpetual, &requests)
            .expect("a round")
            .outcome
    };
    let outcome = fetch();
    assert_eq!(
        outcome.rejected.iter().collect::<Vec<_>>(),
        ["NOPE"],
        "ETH is listed, without a price"
    );
    assert!(outcome.complete);

    let outcome = fetch();
    assert!(outcome.rejected.is_empty());
    assert_eq!(outcome.failed[0].0, ["BTC", "ETH", "NOPE"]);
}

#[test]
fn spot_prices_name_their_own_pair_and_a_rate_limit_stops_the_round() {
    let rig = Rig::new();
    rig.http.on(
        "/info",
        r#"[{"universe":[]},[{"coin":"@107","markPx":"59.0","prevDayPx":"65.0","dayNtlVlm":"2.0"}]]"#,
    );
    let venue = venue(&rig);
    let spot = [QuoteRequest::plain(DataSource::Hyperliquid, "@107")];
    let outcome = venue.fetch_quotes(Market::Spot, &spot).unwrap().outcome;
    assert_eq!(outcome.quotes["@107"].price, 59.0);

    rig.http.on_raw("/info", 429, "", &[]);
    let perps = ["BTC", "xyz:SP500"].map(|id| QuoteRequest::plain(DataSource::Hyperliquid, id));
    let outcome = venue
        .fetch_quotes(Market::Perpetual, &perps)
        .unwrap()
        .outcome;
    assert_eq!(outcome.failed.len(), 2);
    assert!(
        outcome
            .failed
            .iter()
            .all(|(_, error)| error.is_rate_limited())
    );
    assert_eq!(rig.http.sent().len(), 2);
}
