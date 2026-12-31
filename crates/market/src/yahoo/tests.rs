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

/// `range=5d&interval=1d` as Yahoo answered it on 2026-12-31, shortened to its last days.
const UNKNOWN_EXCHANGES: [(&str, &str); 3] = [
    (
        "SHEL.L",
        r#"{"chart":{"result":[{"meta":{"currency":"GBp","symbol":"SHEL.L","exchangeName":"LSE",
        "fullExchangeName":"LSE","instrumentType":"EQUITY","hasPrePostMarketData":false,"gmtoffset":0,
        "timezone":"GMT","exchangeTimezoneName":"Europe/London","regularMarketPrice":3924.0},
        "timestamp":[1798617600,1798704000],"indicators":{"quote":[{"open":[3887.5,3919.0],
        "high":[3910.5,3944.0],"low":[3874.0,3915.5],"close":[3886.5,3924.0],
        "volume":[7438639,4077813]}]}}],"error":null}}"#,
    ),
    (
        "7203.T",
        r#"{"chart":{"result":[{"meta":{"currency":"JPY","symbol":"7203.T","exchangeName":"JPX",
        "fullExchangeName":"Tokyo","instrumentType":"EQUITY","hasPrePostMarketData":false,
        "gmtoffset":32400,"timezone":"JST","exchangeTimezoneName":"Asia/Tokyo",
        "regularMarketPrice":3627.0},"timestamp":[1798502400,1798588800],"indicators":{"quote":[{
        "open":[3545.0,3599.0],"high":[3572.0,3634.0],"low":[3537.0,3584.0],
        "close":[3554.0,3627.0],"volume":[11459000,15560600]}]}}],"error":null}}"#,
    ),
    (
        "0700.HK",
        r#"{"chart":{"result":[{"meta":{"currency":"HKD","symbol":"0700.HK","exchangeName":"HKG",
        "fullExchangeName":"HKSE","instrumentType":"EQUITY","hasPrePostMarketData":false,
        "gmtoffset":28800,"timezone":"HKT","exchangeTimezoneName":"Asia/Hong_Kong",
        "regularMarketPrice":350.6},"timestamp":[1798594200,1798680600],"indicators":{"quote":[{
        "open":[347.0,350.0],"high":[357.3999938964844,354.3999938964844],
        "low":[345.79998779296875,346.3999938964844],"close":[352.79998779296875,null],
        "volume":[17828244,11395868]}]}}],"error":null}}"#,
    ),
];

/// What the core crate says of such a listing (no known hours, no known currency) holds because
/// none is ever charted: a suffix that is charted needs its row in `yahoo_listing::LISTINGS`.
#[test]
fn a_listing_on_an_unknown_exchange_is_refused_and_never_a_us_share() {
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};
    for (symbol, body) in UNKNOWN_EXCHANGES {
        assert!(DataSource::Yahoo.is_on_unknown_exchange(symbol), "{symbol}");
        assert!(!DataSource::Yahoo.is_us_stock(symbol), "{symbol}");
        for timeframe in [Timeframe::DAY_1, Timeframe::HOUR_1] {
            let rig = Rig::new();
            rig.http.on(&format!("/v8/finance/chart/{symbol}?"), body);
            let error = venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &VenueSymbol::new(DataSource::Yahoo, symbol),
                    timeframe,
                    3,
                ))
                .unwrap_err();
            assert_eq!(error.kind, ErrorKind::UnknownSymbol, "{symbol} {timeframe}");
        }
    }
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

const SAUDI_QUOTES: &str = r#"{"quoteResponse":{"result":[
{"symbol":"2222.SR","exchange":"SAU","quoteType":"EQUITY","currency":"SAR","regularMarketPrice":26.1,
"regularMarketPreviousClose":26.44,"regularMarketVolume":8952668,"regularMarketTime":1797337175},
{"symbol":"1120.SR","exchange":"SAU","quoteType":"EQUITY","currency":"USD","regularMarketPrice":59.15}],
"error":null}}"#;

const COLOMBIAN_QUOTES: &str = r#"{"quoteResponse":{"result":[
{"symbol":"ECOPETROL.CL","exchange":"BVC","quoteType":"EQUITY","currency":"COP","regularMarketPrice":2185,
"regularMarketPreviousClose":2135,"regularMarketVolume":33847070,"regularMarketTime":1797463200},
{"symbol":"BVC.CL","exchange":"BVC","quoteType":"EQUITY","currency":"USD","regularMarketPrice":15.0}],
"error":null}}"#;

#[test]
fn a_colombian_share_is_priced_in_pesos_and_one_priced_otherwise_is_refused() {
    let rig = Rig::new();
    rig.http.on("/v7/finance/quote?", COLOMBIAN_QUOTES);
    let fetched = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[
                QuoteRequest::plain(DataSource::Yahoo, "ECOPETROL.CL"),
                QuoteRequest::plain(DataSource::Yahoo, "BVC.CL"),
            ],
        )
        .expect("an answer");
    let quote = &fetched.outcome.quotes["ECOPETROL.CL"];
    assert_eq!(quote.price, 2185.0);
    assert_eq!(quote.previous_day_price, Some(2135.0));
    assert!(fetched.outcome.rejected.contains("BVC.CL"));
}

#[test]
fn a_saudi_share_is_priced_in_riyals_and_one_priced_otherwise_is_refused() {
    let rig = Rig::new();
    rig.http.on("/v7/finance/quote?", SAUDI_QUOTES);
    let fetched = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[
                QuoteRequest::plain(DataSource::Yahoo, "2222.SR"),
                QuoteRequest::plain(DataSource::Yahoo, "1120.SR"),
            ],
        )
        .expect("an answer");
    let quote = &fetched.outcome.quotes["2222.SR"];
    assert_eq!(quote.price, 26.1);
    assert_eq!(quote.previous_day_price, Some(26.44));
    assert!(fetched.outcome.rejected.contains("1120.SR"));
}
