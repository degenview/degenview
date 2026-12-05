//! What spans Yahoo's files: a venue, recorded answers, and the handshake that gets requests
//! through.

use super::Yahoo;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;

pub(super) fn venue(rig: &Rig) -> Yahoo {
    Yahoo::new(&rig.context())
}

/// Three daily bars, oldest first, stamped at 09:30 New York (14:30 UTC) on 2026-11-11 to 13.
pub(super) const DAYS: &str = r#"{"chart":{"result":[{"meta":{"symbol":"AAPL","currency":"USD","exchangeName":"NMS","instrumentType":"EQUITY","dataGranularity":"1d"},
"timestamp":[1794407400,1794493800,1794580200],
"indicators":{"quote":[{"open":[1,2,3],"high":[2,3,4],"low":[0.5,1.5,2.5],"close":[1.5,2.5,3.5],
"volume":[10,20,30]}]}}],"error":null}}"#;

/// Two 5 minute bars from 09:30 New York on 2026-11-13 and a row with no trade between them and
/// after: nulls, as Yahoo writes them.
pub(super) const MINUTES: &str = r#"{"chart":{"result":[{"meta":{"symbol":"AAPL","currency":"USD","exchangeName":"NMS","instrumentType":"EQUITY","dataGranularity":"5m"},
"timestamp":[1794580200,1794580500,1794580800],
"indicators":{"quote":[{"open":[100,101,null],"high":[101,102,null],"low":[99,100,null],
"close":[100.5,101.5,null],"volume":[1000,null,null]}]}}],"error":null}}"#;

pub(super) const SEARCH: &str = r#"{"explains":[],"count":4,"quotes":[
{"symbol":"AAPL","shortname":"Apple Inc.","longname":"Apple Inc.","quoteType":"EQUITY","exchange":"NMS"},
{"symbol":"APC.DE","shortname":"APPLE","quoteType":"EQUITY","exchange":"GER"},
{"symbol":"SPY","shortname":"SPDR S&P 500","longname":"SPDR S&P 500 ETF Trust","quoteType":"ETF","exchange":"PCX"},
{"symbol":"BTC-USD","shortname":"Bitcoin USD","quoteType":"CRYPTOCURRENCY","exchange":"CCC"}
]}"#;

/// AAPL on Monday 2026-11-16 before the open: its regular price is Friday's close (190.5, at the
/// 21:00 UTC close), a post market price from that evening and a pre market price from 06:00 New
/// York today. `GONE` is not in the answer.
pub(super) const QUOTES_AFTER_HOURS: &str = r#"{"quoteResponse":{"result":[{"symbol":"AAPL","exchange":"NMS","quoteType":"EQUITY","currency":"USD",
"regularMarketPrice":190.5,"regularMarketPreviousClose":188.0,"regularMarketVolume":1000000,
"regularMarketTime":1794603600,"postMarketPrice":190.9,"postMarketTime":1794605400,
"preMarketPrice":192.0,"preMarketTime":1794826800}],"error":null}}"#;

/// Recorded 2026-12-05, `meta` cut to what is read and the rows to a few: 5 minute bars of
/// `SENEA` on 2026-11-12, five days before its 5:1 split, and of `INVZ` on 2026-12-01, three days
/// before its 1:20. `_BEFORE` is a range that ends that day, `_AFTER` the same bars from a range
/// that reaches past the split, `_SPLITS` the daily request that lists it (two rows kept). Each
/// intraday answer ends in the price now.
pub(super) const SENEA_BEFORE: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"SENEA","exchangeName":"NMS","instrumentType":"EQUITY","dataGranularity":"5m"},"timestamp":[1794506400,1794506700,1794507000,1794507300,1794507600,1794507900,1796418000],
"indicators":{"quote":[{"open":[null,null,null,169.00999450683594,168.1300048828125,null,36.650001525878906],"high":[null,null,null,169.00999450683594,168.1300048828125,null,36.650001525878906],"low":[null,null,null,169.00999450683594,168.1300048828125,null,36.650001525878906],"close":[null,null,null,169.00999450683594,168.1300048828125,null,36.650001525878906],"volume":[null,null,null,481,370,null,0]}]}}],"error":null}}"#;
pub(super) const SENEA_AFTER: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"SENEA","exchangeName":"NMS","instrumentType":"EQUITY","dataGranularity":"5m"},"timestamp":[1794506400,1794506700,1794507000,1794507300,1794507600,1794507900,1796418000],"events":{"splits":{"1794925800":{"date":1794925800,"numerator":5.0,"denominator":1.0,"splitRatio":"5:1"}}},
"indicators":{"quote":[{"open":[null,null,null,33.801998138427734,33.625999450683594,null,36.650001525878906],"high":[null,null,null,33.801998138427734,33.625999450683594,null,36.650001525878906],"low":[null,null,null,33.801998138427734,33.625999450683594,null,36.650001525878906],"close":[null,null,null,33.801998138427734,33.625999450683594,null,36.650001525878906],"volume":[null,null,null,481,370,null,0]}]}}],"error":null}}"#;
pub(super) const SENEA_SPLITS: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"SENEA","exchangeName":"NMS","instrumentType":"EQUITY","dataGranularity":"1d"},"timestamp":[1793889000,1793975400],"events":{"splits":{"1794925800":{"date":1794925800,"numerator":5.0,"denominator":1.0,"splitRatio":"5:1"}}},
"indicators":{"quote":[{"open":[29.464000701904297,28.56399917602539],"high":[30.691999435424805,30.65999984741211],"low":[27.260000228881836,28.56399917602539],"close":[28.841999053955078,30.20800018310547],"volume":[725500,478500]}]}}],"error":null}}"#;
pub(super) const INVZ_BEFORE: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"INVZ","exchangeName":"NCM","instrumentType":"EQUITY","dataGranularity":"5m"},"timestamp":[1796148000,1796148300,1796148600,1796148900,1796149200,1796149500,1796418000],
"indicators":{"quote":[{"open":[0.13590000569820404,0.13580000400543213,0.13539999723434448,0.13429999351501465,0.13349999487400055,0.13249999284744263,2.809999942779541],"high":[0.13650000095367432,0.13580000400543213,0.13564999401569366,0.13429999351501465,0.1335500031709671,0.13249999284744263,2.809999942779541],"low":[0.13590000569820404,0.13535000383853912,0.13439999520778656,0.13349999487400055,0.13300000131130219,0.13144999742507935,2.809999942779541],"close":[0.13600000739097595,0.13539999723434448,0.13439999520778656,0.13349999487400055,0.13300000131130219,0.13144999742507935,2.809999942779541],"volume":[37653,14482,63522,29380,26730,12528,0]}]}}],"error":null}}"#;
pub(super) const INVZ_AFTER: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"INVZ","exchangeName":"NCM","instrumentType":"EQUITY","dataGranularity":"5m"},"timestamp":[1796148000,1796148300,1796148600,1796148900,1796149200,1796149500,1796418000],"events":{"splits":{"1796394600":{"date":1796394600,"numerator":1.0,"denominator":20.0,"splitRatio":"1:20"}}},
"indicators":{"quote":[{"open":[2.7180001735687256,2.7160000801086426,2.7079999446868896,2.685999870300293,2.669999837875366,2.6499998569488525,2.809999942779541],"high":[2.7300000190734863,2.7160000801086426,2.7129998207092285,2.685999870300293,2.6710000038146973,2.6499998569488525,2.809999942779541],"low":[2.7180001735687256,2.7070000171661377,2.687999963760376,2.669999837875366,2.6600000858306885,2.628999948501587,2.809999942779541],"close":[2.7200002670288086,2.7079999446868896,2.687999963760376,2.669999837875366,2.6600000858306885,2.628999948501587,2.809999942779541],"volume":[37653,14482,63522,29380,26730,12528,0]}]}}],"error":null}}"#;
pub(super) const INVZ_SPLITS: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"INVZ","exchangeName":"NCM","instrumentType":"EQUITY","dataGranularity":"1d"},"timestamp":[1795530600,1795617000],"events":{"splits":{"1796394600":{"date":1796394600,"numerator":1.0,"denominator":20.0,"splitRatio":"1:20"}}},
"indicators":{"quote":[{"open":[2.200000047683716,2.200000047683716],"high":[2.299999952316284,2.3399999141693115],"low":[1.899999976158142,2.1600000858306885],"close":[2.2799999713897705,2.319999933242798],"volume":[180225,296210]}]}}],"error":null}}"#;

const COOKIE: &str =
    "A3=d=AQAB&S=xyz; Expires=Thu, 2 Dec 2027 04:56:21 GMT; Domain=.yahoo.com; Secure";

fn requests() -> [QuoteRequest; 1] {
    [QuoteRequest::plain(DataSource::Yahoo, "AAPL")]
}

#[test]
fn a_refused_request_gets_a_cookie_from_a_404_and_a_crumb_and_is_asked_again_with_both() {
    let rig = Rig::new();
    rig.http
        .on_raw("/v7/finance/quote?", 401, "Unauthorized", &[]);
    rig.http
        .on_raw("fc.yahoo.com", 404, "<html>", &[COOKIE, "B=1; Path=/"]);
    rig.http.on("getcrumb", "crumb/1");
    rig.http.on("/v7/finance/quote?", QUOTES_AFTER_HOURS);
    let yahoo = venue(&rig);
    let fetched = yahoo
        .fetch_quotes(Market::Spot, &requests())
        .expect("quotes");
    assert_eq!(fetched.outcome.quotes.len(), 1);
    let sent = rig.http.sent();
    let header = |sent: &crate::ports::fakes::Sent, name: &str| {
        sent.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(sent.len(), 4, "{:?}", rig.http.urls());
    // Bare first, as a browser would.
    assert_eq!(
        sent[0].url,
        "https://query1.finance.yahoo.com/v7/finance/quote?symbols=AAPL"
    );
    assert_eq!(header(&sent[0], "Cookie"), None);
    assert!(header(&sent[0], "User-Agent").is_some_and(|agent| agent.starts_with("Mozilla/5.0")));
    assert_eq!(sent[1].url, "https://fc.yahoo.com/consent");
    assert_eq!(
        sent[2].url,
        "https://query1.finance.yahoo.com/v1/test/getcrumb"
    );
    assert_eq!(
        header(&sent[2], "Cookie").as_deref(),
        Some("A3=d=AQAB&S=xyz; B=1")
    );
    assert_eq!(
        sent[3].url,
        "https://query1.finance.yahoo.com/v7/finance/quote?symbols=AAPL&crumb=crumb%2F1"
    );
    assert_eq!(
        header(&sent[3], "Cookie").as_deref(),
        Some("A3=d=AQAB&S=xyz; B=1")
    );
}

#[test]
fn the_session_is_kept_so_the_next_request_carries_the_crumb_at_once() {
    let rig = Rig::new();
    rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
    rig.http.on_raw("fc.yahoo.com", 404, "", &[COOKIE]);
    rig.http.on("getcrumb", "crumb1");
    rig.http.on("/v7/finance/quote?", QUOTES_AFTER_HOURS);
    rig.http.on("/v7/finance/quote?", QUOTES_AFTER_HOURS);
    let yahoo = venue(&rig);
    yahoo
        .fetch_quotes(Market::Spot, &requests())
        .expect("first");
    yahoo
        .fetch_quotes(Market::Spot, &requests())
        .expect("second");
    let urls = rig.http.urls();
    assert_eq!(urls.len(), 5);
    assert!(urls[4].ends_with("&crumb=crumb1"));
}

#[test]
fn a_200_that_says_the_crumb_is_invalid_is_a_refusal_too() {
    let rig = Rig::new();
    rig.http.on(
        "/v7/finance/quote?",
        r#"{"finance":{"error":{"description":"Invalid Crumb"}}}"#,
    );
    rig.http.on_raw("fc.yahoo.com", 404, "", &[COOKIE]);
    rig.http.on("getcrumb", "crumb1");
    rig.http.on("/v7/finance/quote?", QUOTES_AFTER_HOURS);
    assert_eq!(
        venue(&rig)
            .fetch_quotes(Market::Spot, &requests())
            .expect("quotes")
            .outcome
            .quotes
            .len(),
        1
    );
}

#[test]
fn a_host_that_keeps_refusing_is_one_handshake_and_one_more_try_and_then_the_refusal() {
    let rig = Rig::new();
    rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
    rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
    rig.http.on_raw("fc.yahoo.com", 404, "", &[COOKIE]);
    rig.http.on("getcrumb", "crumb1");
    let error = venue(&rig)
        .fetch_quotes(Market::Spot, &requests())
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Refused(_)), "{error:?}");
    assert_eq!(rig.http.urls().len(), 4);
}

#[test]
fn no_cookie_or_no_crumb_is_a_refusal_in_words_and_a_429_a_rate_limit() {
    let rig = Rig::new();
    rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
    rig.http.on_raw("fc.yahoo.com", 404, "", &[]);
    let error = venue(&rig)
        .fetch_quotes(Market::Spot, &requests())
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Refused(_)));

    let rig = Rig::new();
    rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
    rig.http.on_raw("fc.yahoo.com", 404, "", &[COOKIE]);
    rig.http.on("getcrumb", "Too Many Requests");
    let error = venue(&rig)
        .fetch_quotes(Market::Spot, &requests())
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Refused(_)));

    let rig = Rig::new();
    rig.http
        .on_raw("/v7/finance/quote?", 429, "Too Many Requests", &[]);
    let error = venue(&rig)
        .fetch_quotes(Market::Spot, &requests())
        .unwrap_err();
    assert!(error.is_rate_limited());
    assert_eq!(rig.http.urls().len(), 1);
}

#[test]
fn candles_go_out_bare_without_a_crumb() {
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};
    let rig = Rig::new();
    rig.http.on("/v8/finance/chart/AAPL?", DAYS);
    venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &VenueSymbol::new(DataSource::Yahoo, "AAPL"),
            Timeframe::DAY_1,
            3,
        ))
        .expect("bars");
    assert!(!rig.http.urls()[0].contains("crumb"));
}

const LONDON_CHART: &str = r#"{"chart":{"result":[{"meta":{"symbol":"VOD.L","currency":"GBp",
"exchangeName":"LSE","instrumentType":"EQUITY","dataGranularity":"1d"},"timestamp":[1794407400],
"indicators":{"quote":[{"open":[100],"high":[101],"low":[99],"close":[100.5],"volume":[10]}]}}],
"error":null}}"#;

#[test]
fn a_market_that_is_not_a_us_stock_in_dollars_is_never_charted_or_priced() {
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};
    let rig = Rig::new();
    rig.http.on("/v8/finance/chart/VOD.L?", LONDON_CHART);
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &VenueSymbol::new(DataSource::Yahoo, "VOD.L"),
            Timeframe::DAY_1,
            3,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);

    let rig = Rig::new();
    rig.http.on(
        "/v7/finance/quote?",
        r#"{"quoteResponse":{"result":[{"symbol":"VOD.L","exchange":"LSE","quoteType":"EQUITY",
        "currency":"GBp","regularMarketPrice":107.2}],"error":null}}"#,
    );
    let fetched = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Yahoo, "VOD.L")],
        )
        .expect("an answer");
    assert!(fetched.outcome.quotes.is_empty());
    assert!(fetched.outcome.rejected.contains("VOD.L"));
}

#[test]
fn a_window_before_the_listing_is_an_empty_range_and_not_a_failure() {
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};
    let rig = Rig::new();
    rig.http.on_raw(
        "/v8/finance/chart/RDDT?",
        400,
        r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"Data doesn't exist for startDate = 1000000000, endDate = 1711000000"}}}"#,
        &[],
    );
    let bars = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &VenueSymbol::new(DataSource::Yahoo, "RDDT"),
            Timeframe::DAY_1,
            1_000_000_000_000,
            1_711_000_000_000,
            300,
        ))
        .expect("an empty range");
    assert!(bars.is_empty());
}
