//! Vietcap's wire shapes, read back from recorded answers: the chart's parallel arrays (with
//! a day's stamp put back to the Ho Chi Minh midnight), the listing, and a board row's
//! match/reference prices — plus the requests the paged candle fetch actually sends.

use super::Vci;
use super::catalog::parse_instruments;
use super::wire::{BoardKey, parse_chart, parse_quotes};
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

fn venue(rig: &Rig) -> Vci {
    Vci::new(&rig.context())
}

#[test]
fn intraday_bars_keep_their_utc_open() {
    let body = r#"[{"t":["1796974800"],"o":["47600"],"h":["47800"],"l":["47500"],"c":["47700"],"v":["123456"]}]"#;
    let bars = parse_chart(body, Timeframe::MINUTE_1).expect("chart");
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].open_time, 1_796_974_800_000);
    assert_eq!(bars[0].close_time, 1_796_974_800_000 + 59_999);
    assert_eq!(bars[0].close, 47700.0);
    assert_eq!(bars[0].volume, 123456.0);
}

#[test]
fn a_days_bar_opens_at_the_ho_chi_minh_midnight() {
    // 2026-12-11 stamped 00:00 UTC by Vietcap; the chart cuts its day at ICT midnight
    // (17:00 UTC the day before).
    let body = r#"[{"t":["1796947200"],"o":["47000"],"h":["48300"],"l":["46900"],"c":["47600"],"v":["987654"]}]"#;
    let bars = parse_chart(body, Timeframe::DAY_1).expect("chart");
    assert_eq!(bars[0].open_time, 1_796_947_200_000 - 7 * 3_600_000);
    assert_eq!(bars[0].close_time - bars[0].open_time, 86_400_000 - 1);
}

#[test]
fn an_empty_chart_answer_is_an_empty_range_not_a_failure() {
    for body in ["[]", "[{}]", r#"[{"t":[]}]"#] {
        let bars = parse_chart(body, Timeframe::MINUTE_1).expect("chart");
        assert!(bars.is_empty(), "{body}");
    }
}

#[test]
fn absurd_stamps_are_dropped_not_panicked_on() {
    let body = r#"[{"t":["1000000000000000000","-5","1796974800"],"o":["1","1","47600"],"h":["1","1","47800"],"l":["1","1","47500"],"c":["1","1","47700"],"v":["1","1","123"]}]"#;
    let bars = parse_chart(body, Timeframe::MINUTE_1).expect("chart");
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].close, 47700.0);
}

#[test]
fn a_missing_ohlc_field_falls_back_to_the_close() {
    let body = r#"[{"t":["1796974800","1796974860"],"o":[null,"1"],"h":["2"],"l":["0.5","1"],"c":["10","11"],"v":[null,"5"]}]"#;
    let bars = parse_chart(body, Timeframe::MINUTE_1).expect("chart");
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[0].open, 10.0);
    assert_eq!(bars[0].high, 2.0);
    assert_eq!(bars[0].low, 0.5);
    assert_eq!(bars[0].volume, 0.0);
    assert_eq!(bars[1].high, 11.0, "a missing high falls back to the close");
    assert_eq!(bars[1].volume, 5.0);
}

const BARS: &str = r#"[{"t":["1796974980","1796975040","1796975100"],"o":["47750","47700","47600"],"h":["47850","47800","47600"],"l":["47700","47700","47600"],"c":["47700","47700","47600"],"v":["157100","91600","678500"]}]"#;

fn sent_body(rig: &Rig) -> serde_json::Value {
    let body = rig.http.sent().into_iter().find_map(|sent| sent.body);
    serde_json::from_str(&body.expect("a body")).expect("json body")
}

#[test]
fn the_newest_page_asks_countback_from_now_and_reads_oldest_first() {
    let rig = Rig::new();
    rig.http.on("/gap-chart", BARS);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 3))
        .expect("candles");
    assert_eq!(candles.len(), 3);
    assert_eq!(candles[0].open_time, 1_796_974_980_000);
    assert_eq!(candles[0].volume, 157_100.0);
    let body = sent_body(&rig);
    assert_eq!(body["symbols"], serde_json::json!(["FPT"]));
    assert_eq!(body["timeFrame"], "ONE_MINUTE");
    assert_eq!(body["countBack"], 3);
    assert_eq!(body["from"], 0);
    assert!(body["to"].as_i64().is_some(), "{body}");
}

#[test]
fn a_range_ending_on_a_bar_open_asks_for_the_second_before_it() {
    let rig = Rig::new();
    rig.http.on("/gap-chart", BARS);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let end = 1_796_975_100_000; // the last fixture bar's open, exactly
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::MINUTE_1,
            0,
            end,
            2,
        ))
        .expect("candles");
    assert_eq!(candles.len(), 2, "the cursor bar is dropped, two remain");
    assert_eq!(candles[1].open_time, 1_796_975_040_000);
    let body = sent_body(&rig);
    assert_eq!(body["to"], 1_796_975_099);
    assert_eq!(body["countBack"], 2, "as many as wanted");
}

#[test]
fn a_rate_limit_is_told_as_one() {
    let rig = Rig::new();
    rig.http.on_raw("/gap-chart", 429, "busy", &[]);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 3))
        .expect_err("rate limited");
    assert_eq!(error.kind, ErrorKind::RateLimited);
}

const QUOTES: &str = r#"[
    {"listingInfo":{"symbol":"FPT","refPrice":47600},"matchPrice":{"matchPrice":47700,"referencePrice":47600}},
    {"listingInfo":{"symbol":"A32","refPrice":28700},"matchPrice":{"matchPrice":0,"referencePrice":28700}},
    {"listingInfo":{"symbol":""},"matchPrice":0}
]"#;

#[test]
fn quotes_read_match_and_reference_and_fall_back_to_the_reference() {
    let rig = Rig::new();
    rig.http.on("/getList", QUOTES);
    let asked = [
        QuoteRequest::plain(DataSource::Vci, "FPT"),
        QuoteRequest::plain(DataSource::Vci, "A32"),
        QuoteRequest::plain(DataSource::Vci, "NOPE"),
    ];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("quotes");
    let fpt = &fetched.outcome.quotes["FPT"];
    assert_eq!(fpt.price, 47700.0);
    assert_eq!(fpt.previous_day_price, Some(47600.0));
    // Nothing traded today: the reference price stands in for the last known one.
    assert_eq!(fetched.outcome.quotes["A32"].price, 28700.0);
    assert_eq!(
        fetched.outcome.quotes["A32"].previous_day_price,
        Some(28700.0)
    );
    assert!(fetched.outcome.rejected.contains("NOPE"));
    assert!(fetched.outcome.complete);
    let body = serde_json::from_str::<serde_json::Value>(
        &rig.http.sent()[0].body.clone().expect("a body"),
    )
    .expect("json body");
    assert_eq!(body["symbols"], serde_json::json!(["FPT", "A32", "NOPE"]));
}

#[test]
fn a_board_row_reads_match_and_reference_prices() {
    let body = r#"[
        {"listingInfo":{"symbol":"FPT","refPrice":48000},"matchPrice":{"matchPrice":47700,"referencePrice":48000}},
        {"listingInfo":{"symbol":"VCB"},"matchPrice":51200}
    ]"#;
    let quotes = parse_quotes(body, BoardKey::Symbol).expect("quotes");
    assert_eq!(quotes.get("FPT"), Some(&(47700.0, Some(48000.0))));
    assert_eq!(quotes.get("VCB"), Some(&(51200.0, None)));
}

#[test]
fn the_headline_indices_are_among_the_indices() {
    for (ticker, _) in degenview_market_core::market::grammar::vci::HEADLINE_INDICES {
        assert!(
            degenview_market_core::market::grammar::vci::INDICES.contains(&ticker),
            "{ticker}"
        );
    }
}

#[test]
fn a_zero_reference_never_masks_the_fallback() {
    let body = r#"[{"listingInfo":{"symbol":"FPT","refPrice":0},"matchPrice":{"matchPrice":47700,"referencePrice":47600}}]"#;
    let quotes = parse_quotes(body, BoardKey::Symbol).expect("quotes");
    assert_eq!(quotes.get("FPT"), Some(&(47700.0, Some(47600.0))));
}

const LISTING: &str = r#"{"ticker_info":[
    {"ticker":"FPT","organ_name":"Công ty Cổ phần FPT"},
    {"ticker":"VNM","organ_name":"Công ty Cổ phần Sữa Việt Nam"},
    {"ticker":"fpt","organ_name":"Duplicate row the listing repeats"},
    {"ticker":" ","organ_name":"junk"}
]}"#;

#[test]
fn search_finds_listings_by_ticker_and_by_unaccented_company_words() {
    let rig = Rig::new();
    rig.http.on("/get_all_tickers", LISTING);
    let vci = venue(&rig);
    let by_ticker = vci.search_tickers("fpt").expect("hits").hits;
    assert!(
        by_ticker.iter().any(|hit| hit.full_symbol == "FPT"),
        "{by_ticker:?}"
    );
    // The listing repeats FPT; it is asked for once, not twice.
    assert_eq!(
        by_ticker
            .iter()
            .filter(|hit| hit.full_symbol == "FPT")
            .count(),
        1,
        "{by_ticker:?}"
    );
    let by_name = vci.search_tickers("sua viet").expect("hits").hits;
    assert!(
        by_name.iter().any(|hit| hit.full_symbol == "VNM"),
        "{by_name:?}"
    );
    assert_eq!(rig.http.sent().len(), 1, "one list for every search");
}

#[test]
fn the_indices_are_found_without_asking_anyone() {
    let rig = Rig::new();
    let vci = venue(&rig);
    for query in ["vnindex", "vnfin", "hnxupcom"] {
        let hits = vci.known_tickers(query).hits;
        assert!(!hits.is_empty(), "{query}");
    }
    assert!(rig.http.sent().is_empty(), "known tickers ask nobody");
}

#[test]
fn the_listing_keeps_only_named_tickers() {
    let listed = parse_instruments(LISTING).expect("listing");
    assert_eq!(listed.len(), 2);
}

#[test]
fn a_sector_index_is_found_by_search_once_the_listing_loads() {
    let rig = Rig::new();
    rig.http.on("/get_all_tickers", LISTING);
    let vci = venue(&rig);
    for query in ["vnfin", "vnm", "vnmid"] {
        let hits = vci.search_tickers(query).expect("hits").hits;
        assert!(
            hits.iter()
                .any(|hit| hit.full_symbol == query.to_uppercase()),
            "{query}: {hits:?}"
        );
    }
}

#[test]
fn a_broken_answer_is_transient_not_a_refusal() {
    let rig = Rig::new();
    rig.http.on_raw("/gap-chart", 500, "broken", &[]);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 3))
        .expect_err("broken venue");
    assert!(error.is_transient(), "{error:?}");
    assert_ne!(error.kind, ErrorKind::Refused(None));
}

#[test]
fn a_missing_market_is_told_as_one() {
    let rig = Rig::new();
    rig.http.on_raw("/gap-chart", 404, "nope", &[]);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 3))
        .expect_err("unknown symbol");
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

/// `count` one-minute bars from `first` (whole seconds), as the chart answers them.
fn minute_bars(first: i64, count: usize) -> String {
    let times = (0..count)
        .map(|i| format!("\"{}\"", first + i as i64 * 60))
        .collect::<Vec<_>>()
        .join(",");
    let flat = (0..count).map(|_| "\"1\"").collect::<Vec<_>>().join(",");
    format!(
        r#"[{{"t":[{times}],"o":[{flat}],"h":[{flat}],"l":[{flat}],"c":[{flat}],"v":[{flat}]}}]"#
    )
}

#[test]
fn a_folded_length_pages_past_one_request_within_one_call() {
    // 200 candles of 30m fold from 6,030 one-minute bars: more than one page of 5,000.
    let rig = Rig::new();
    let page = minute_bars(1_796_974_800, 5_000);
    // Each recorded reply is given once: one answer per page the pager asks for.
    rig.http.on("/gap-chart", &page);
    rig.http.on("/gap-chart", &page);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    let end = (1_796_974_800 + 5_000 * 60) * 1_000;
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::MINUTE_30,
            0,
            end,
            200,
        ))
        .expect("candles");
    assert!(candles.len() > 100, "{} candles", candles.len());
    assert!(
        rig.http.sent().len() >= 2,
        "{} requests",
        rig.http.sent().len()
    );
    let second: serde_json::Value =
        serde_json::from_str(&rig.http.sent()[1].body.clone().expect("a body")).expect("json body");
    assert_eq!(second["countBack"], 1_030, "the rest of the fold");
}

const DAYS: &str = r#"[{"t":["1796774400","1796860800","1796947200"],"o":["47000","47100","47000"],"h":["48300","48300","48300"],"l":["46900","46900","46900"],"c":["47600","47600","47600"],"v":["1","1","1"]}]"#;

#[test]
fn a_daily_range_ending_on_a_bar_open_keeps_the_days_before_it() {
    let rig = Rig::new();
    rig.http.on("/gap-chart", DAYS);
    let symbol = VenueSymbol::new(DataSource::Vci, "FPT");
    // The last fixture day's Ho Chi Minh open, exactly: 2026-12-11 00:00 UTC less seven hours.
    let end = 1_796_947_200_000 - 7 * 3_600_000;
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            end,
            2,
        ))
        .expect("candles");
    let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
    assert_eq!(
        opens,
        [
            1_796_774_400_000 - 7 * 3_600_000,
            1_796_860_800_000 - 7 * 3_600_000
        ]
    );
    let body = sent_body(&rig);
    assert_eq!(body["to"], end / 1_000 - 1);
    assert_eq!(body["countBack"], 2, "as many as wanted");
}

const INDEX_DAYS: &str = r#"[{"t":["1796947200","1797206400"],"o":["1658.92","1669.75"],"h":["1670","1672"],"l":["1650","1660"],"c":["1658.92","1664.3"],"v":["1","1"]}]"#;

#[test]
fn an_index_is_priced_from_its_last_two_days_not_from_the_board() {
    // The board answers an index with zeros and no reference price; the chart has its closes.
    let rig = Rig::new();
    rig.http.on("/getList", QUOTES);
    rig.http.on("/gap-chart", INDEX_DAYS);
    let asked = [
        QuoteRequest::plain(DataSource::Vci, "FPT"),
        QuoteRequest::plain(DataSource::Vci, "VNINDEX"),
    ];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("quotes");
    let index = &fetched.outcome.quotes["VNINDEX"];
    assert_eq!(index.price, 1664.3);
    assert_eq!(index.previous_day_price, Some(1658.92));
    assert_eq!(fetched.outcome.quotes["FPT"].price, 47700.0);
    assert!(fetched.outcome.rejected.is_empty());
    let sent = rig.http.sent();
    let board: serde_json::Value =
        serde_json::from_str(&sent[0].body.clone().expect("a body")).expect("json body");
    assert_eq!(
        board["symbols"],
        serde_json::json!(["FPT"]),
        "no index on the board"
    );
    let chart: serde_json::Value =
        serde_json::from_str(&sent[1].body.clone().expect("a body")).expect("json body");
    assert_eq!(chart["symbols"], serde_json::json!(["VNINDEX"]));
    assert_eq!(chart["timeFrame"], "ONE_DAY");
    assert_eq!(chart["countBack"], 2);
}

#[test]
fn an_index_with_no_days_is_rejected_and_a_failed_chart_is_reported() {
    let rig = Rig::new();
    rig.http.on("/gap-chart", "[]");
    let asked = [QuoteRequest::plain(DataSource::Vci, "VN30")];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("quotes");
    assert!(fetched.outcome.rejected.contains("VN30"));

    let rig = Rig::new();
    rig.http.on_raw("/gap-chart", 429, "busy", &[]);
    let asked = [QuoteRequest::plain(DataSource::Vci, "VN30")];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("quotes");
    assert!(fetched.outcome.quotes.is_empty());
    assert_eq!(fetched.outcome.failed.len(), 1);
    assert_eq!(fetched.outcome.failed[0].1.kind, ErrorKind::RateLimited);
}

#[test]
fn a_failed_board_fails_its_shares_and_not_the_indices() {
    let rig = Rig::new();
    rig.http.on_raw("/getList", 500, "broken", &[]);
    rig.http.on("/gap-chart", INDEX_DAYS);
    let asked = [
        QuoteRequest::plain(DataSource::Vci, "FPT"),
        QuoteRequest::plain(DataSource::Vci, "VNINDEX"),
    ];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("quotes");
    assert_eq!(fetched.outcome.quotes["VNINDEX"].price, 1664.3);
    assert_eq!(fetched.outcome.failed.len(), 1);
    assert_eq!(fetched.outcome.failed[0].0, ["FPT"]);
    assert!(fetched.outcome.failed[0].1.is_transient());
}

#[test]
fn a_ticker_is_listed_as_its_company_from_the_search_list() {
    let rig = Rig::new();
    rig.http.on("/get_all_tickers", LISTING);
    let vci = venue(&rig);
    let listing = vci.stock_listing("fpt").expect("listing").expect("listed");
    assert_eq!(listing.company, "Công ty Cổ phần FPT");
    assert_eq!(listing.exchange, None);
    assert_eq!(vci.stock_listing("NOSUCH").expect("listing"), None);
    // An index is named by its own table row, not left unnamed.
    let index = vci
        .stock_listing("hnxindex")
        .expect("listing")
        .expect("listed");
    assert_eq!(index.company, "HNX-Index");
    assert_eq!(rig.http.sent().len(), 1, "one list for every lookup");
}

#[test]
fn a_list_that_cannot_be_had_is_an_error_not_an_unlisted_ticker() {
    let rig = Rig::new();
    rig.http.on_raw("/get_all_tickers", 500, "broken", &[]);
    let error = venue(&rig).stock_listing("FPT").expect_err("no list");
    assert!(error.is_transient(), "{error:?}");
}

const FUTURE_CODES: &str = r#"[{"symbol":"41I1H1000"},{"symbol":"41I1H2000"}]"#;

/// The board's answer for two contracts, as recorded 2026-12-19: the trade is on the contract's
/// code, which names the rolling market it is now.
const FUTURE_BOARD: &str = r#"[
    {"listingInfo":{"symbol":"41I1H1000","mappingSymbol":"VN30F1M","refPrice":1747.7},
     "matchPrice":{"symbol":"41I1H1000","matchPrice":1740,"referencePrice":1747.7}},
    {"listingInfo":{"symbol":"41I1H2000","mappingSymbol":"VN30F2M","refPrice":1752.1},
     "matchPrice":{"symbol":"41I1H2000","matchPrice":1739,"referencePrice":1752.1}}
]"#;

fn ask(symbols: &[&str]) -> Vec<QuoteRequest> {
    symbols
        .iter()
        .map(|symbol| QuoteRequest::plain(DataSource::Vci, symbol))
        .collect()
}

#[test]
fn a_future_is_quoted_by_the_contract_its_rolling_name_means() {
    let rig = Rig::new();
    rig.http.on("/getByGroup?group=FU_INDEX", FUTURE_CODES);
    rig.http.on("/getList", FUTURE_BOARD);
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &ask(&["VN30F1M", "VN30F2M", "VN100F1M"]))
        .expect("quotes");
    let quote = &fetched.outcome.quotes["VN30F2M"];
    assert_eq!(
        (quote.price, quote.previous_day_price),
        (1739.0, Some(1752.1))
    );
    assert_eq!(fetched.outcome.quotes["VN30F1M"].price, 1740.0);
    assert!(fetched.outcome.rejected.contains("VN100F1M"));
    // The group is a GET: the board's is the only body sent.
    assert_eq!(
        sent_body(&rig),
        serde_json::json!({ "symbols": ["41I1H1000", "41I1H2000"] })
    );
}

#[test]
fn a_share_asked_beside_a_future_keeps_its_own_request() {
    let rig = Rig::new();
    rig.http.on(
        "/getList",
        r#"[{"listingInfo":{"symbol":"FPT","refPrice":47750},"matchPrice":{"matchPrice":47050}}]"#,
    );
    rig.http.on("/getByGroup", FUTURE_CODES);
    rig.http.on("/getList", FUTURE_BOARD);
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &ask(&["FPT", "VN30F1M"]))
        .expect("quotes");
    assert_eq!(fetched.outcome.quotes["FPT"].price, 47050.0);
    assert_eq!(fetched.outcome.quotes["VN30F1M"].price, 1740.0);
    assert_eq!(sent_body(&rig), serde_json::json!({ "symbols": ["FPT"] }));
}

#[test]
fn an_empty_contract_group_fails_the_futures_and_rejects_none() {
    let rig = Rig::new();
    rig.http.on("/getByGroup", "[]");
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &ask(&["VN30F1M"]))
        .expect("round");
    assert!(fetched.outcome.rejected.is_empty());
    assert_eq!(fetched.outcome.failed.len(), 1);
    assert_eq!(rig.http.sent().len(), 1, "no board request without codes");
}

#[test]
fn the_index_futures_are_found_and_named_though_the_listing_lacks_them() {
    let rig = Rig::new();
    rig.http.on("/get_all_tickers", LISTING);
    let vci = venue(&rig);
    let found = |query: &str| -> Vec<String> {
        vci.search_tickers(query)
            .expect("hits")
            .hits
            .into_iter()
            .map(|hit| hit.full_symbol)
            .collect()
    };
    assert_eq!(found("vn30f1m"), ["VN30F1M"]);
    assert_eq!(found("VN100 futures").len(), 4);
    assert_eq!(rig.http.sent().len(), 1);
}

#[test]
fn a_future_is_known_and_named_without_the_listing() {
    let rig = Rig::new();
    let vci = venue(&rig);
    assert_eq!(vci.known_tickers("vn30f").hits.len(), 4);
    let listing = vci.stock_listing("VN30F2Q").expect("name").expect("listed");
    assert_eq!(listing.company, "VN30 Futures, 2nd quarter");
    assert!(rig.http.sent().is_empty());
}
