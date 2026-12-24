use super::*;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use crate::venue::streams::QuoteStream;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Timeframe, VenueSymbol};

const LIST: &str = "#STOCK::=TYPE,SYMBOL,DESCRIPTION\n\
    STOCK,AAPL,\"Apple Inc. - Common Stock, Class A\"\n\
    #ETF::=TYPE,SYMBOL,DESCRIPTION\nETF,SPY,SPDR S&P 500\n\
    #FOREX::=TYPE,SYMBOL,DESCRIPTION\nFOREX,EUR/USD,Euro - United States dollar\n";

fn rig(answers: &[&str]) -> (Rig, DxFeed) {
    let rig = Rig::new();
    *rig.dxlink.answers.lock().unwrap() = answers.iter().map(|a| (*a).to_owned()).collect();
    let venue = DxFeed::new(&rig.context());
    (rig, venue)
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::DxFeed, text)
}

/// Newest first, as dxFeed sends a snapshot, its oldest event a removal that ends it.
const CANDLES: &str = r#"{"type":"FEED_DATA","channel":1,"data":[
    {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":4,"time":1794700800000,"open":2,"high":4,"low":1,"close":3,"volume":10},
    {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":0,"time":1794614400000,"open":1,"high":3,"low":1,"close":2,"volume":"NaN"},
    {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":10,"time":0,"open":"NaN","high":"NaN","low":"NaN","close":"NaN"}]}"#;

#[test]
fn a_snapshot_is_read_oldest_first_and_without_its_end_marker() {
    let (rig, venue) = rig(&[CANDLES]);
    let aapl = symbol("AAPL");
    let rows = venue
        .fetch_candles(&CandleRequest::latest(&aapl, Timeframe::DAY_1, 100))
        .unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| (row.close, row.volume))
            .collect::<Vec<_>>(),
        [(2.0, 0.0), (3.0, 10.0)]
    );
    let sent = rig.dxlink.sent.lock().unwrap().remove(0).join("\n");
    assert!(sent.contains(r#""symbol":"AAPL{=d}""#), "{sent}");
    assert!(!sent.contains("AUTH"), "{sent}");
}

#[test]
fn a_shares_intraday_candles_are_the_regular_sessions_and_an_account_signs_in_first() {
    let (rig, venue) = rig(&[CANDLES]);
    *rig.dxlink.token.lock().unwrap() = Some("secret".to_owned());
    let aapl = symbol("AAPL");
    let _ = venue.fetch_candles(&CandleRequest::latest(&aapl, Timeframe::MINUTE_5, 10));
    let sent = rig.dxlink.sent.lock().unwrap().remove(0);
    assert!(sent[1].contains(r#""token":"secret""#), "{sent:?}");
    assert!(sent[4].contains("AAPL{=5m,tho=true,a=s}"), "{sent:?}");
}

#[test]
fn an_indexs_intraday_candles_are_asked_without_a_session() {
    let (rig, venue) = rig(&[]);
    let spx = symbol("SPX");
    let _ = venue.fetch_candles(&CandleRequest::latest(&spx, Timeframe::MINUTE_5, 10));
    let sent = rig.dxlink.sent.lock().unwrap().remove(0).join("\n");
    assert!(sent.contains(r#""symbol":"SPX{=5m}""#), "{sent}");
    assert_eq!(DataSource::DxFeed.market_grid("SPX"), Grid::Utc);
}

#[test]
fn a_symbol_dxfeed_says_nothing_of_has_no_data() {
    let (_, venue) = rig(&[]);
    let unknown = symbol("NOPE");
    let error = venue
        .fetch_candles(&CandleRequest::latest(&unknown, Timeframe::DAY_1, 10))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoData);
}

#[test]
fn quotes_compare_the_last_trade_with_the_close_of_the_day_before_it() {
    let (_, venue) = rig(&[r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Trade","eventSymbol":"AAPL","price":11,"time":1794830300000},
        {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":0,"time":1794787200000,"open":9,"high":11,"low":9,"close":11,"volume":1},
        {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":8,"time":1794700800000,"open":9,"high":10,"low":9,"close":10,"volume":1}]}"#]);
    let requests = [
        QuoteRequest::plain(DataSource::DxFeed, "AAPL"),
        QuoteRequest::plain(DataSource::DxFeed, "NOPE"),
    ];
    let quotes = venue
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome
        .quotes;
    assert_eq!(quotes.len(), 1);
    assert_eq!(quotes["AAPL"].price, 11.0);
    assert_eq!(quotes["AAPL"].previous_day_price, Some(10.0));
    assert!(!quotes["AAPL"].market_closed);
}

#[test]
fn search_reads_the_list_and_asks_about_a_symbol_it_does_not_hold() {
    let (rig, venue) = rig(&[r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Profile","eventSymbol":"MSFT","description":"Microsoft Corp"}]}"#]);
    rig.http.on("demo.dxfeed.com/ipf", LIST);
    let listed = venue.search_tickers("apple").unwrap();
    assert_eq!(
        listed.hits[0].symbol,
        "AAPL — Apple Inc. - Common Stock, Class A"
    );
    let listing = venue.stock_listing("aapl").unwrap().expect("listed");
    assert_eq!(listing.company, "Apple Inc.");
    assert_eq!(venue.stock_listing("NOPE").unwrap(), None);
    let pair = venue.search_tickers("eur/usd").unwrap();
    assert_eq!(pair.hits[0].pair_label(), "EUR/USD");
    let asked = venue.search_tickers("msft").unwrap();
    assert_eq!(asked.hits[0].symbol, "MSFT — Microsoft Corp");
}

#[test]
fn off_is_said_rather_than_nothing_found() {
    let (rig, venue) = rig(&[]);
    *rig.dxlink.off.lock().unwrap() = true;
    assert_eq!(
        venue.search_tickers("aapl").unwrap_err().kind,
        ErrorKind::TerminalOff
    );
    let symbols = [symbol("AAPL")];
    assert!(CandleStream::open(&venue, INFO.id.into(), &symbols, Timeframe::MINUTE_1).is_none());
}

#[test]
fn a_live_message_carries_each_markets_candle_oldest_first() {
    let (_, venue) = rig(&[]);
    let symbols = [symbol("AAPL")];
    let sockets = CandleStream::open(&venue, INFO.id.into(), &symbols, Timeframe::DAY_1).unwrap();
    let updates = (sockets.parse)(crate::venue::socket::Frame::Text(CANDLES));
    assert_eq!(
        updates
            .iter()
            .map(|(symbol, kline)| (symbol.as_str(), kline.close))
            .collect::<Vec<_>>(),
        [("AAPL", 2.0), ("AAPL", 3.0)]
    );
}

#[test]
fn a_share_traded_after_midnight_utc_still_compares_with_the_day_before_its_new_york_one() {
    // 2026-11-17 00:30 UTC is the evening of the 16th in New York.
    let (_, venue) = rig(&[r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Trade","eventSymbol":"AAPL","price":11,"time":1794875400000},
        {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":0,"time":1794787200000,"open":9,"high":11,"low":9,"close":11,"volume":1},
        {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":8,"time":1794700800000,"open":9,"high":10,"low":9,"close":10,"volume":1}]}"#]);
    let requests = [QuoteRequest::plain(DataSource::DxFeed, "AAPL")];
    let quotes = venue
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome
        .quotes;
    assert_eq!(quotes["AAPL"].previous_day_price, Some(10.0));
}

#[test]
fn an_asian_index_compares_with_the_day_before_its_own() {
    // 2026-11-17 02:00 UTC: Hong Kong's morning of the 17th, New York's evening of the 16th.
    let (_, venue) = rig(&[r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Trade","eventSymbol":"HSI:HK","price":12,"time":1794880800000},
        {"eventType":"Candle","eventSymbol":"HSI:HK{=d}","eventFlags":0,"time":1794787200000,"open":9,"high":11,"low":9,"close":11,"volume":1},
        {"eventType":"Candle","eventSymbol":"HSI:HK{=d}","eventFlags":8,"time":1794700800000,"open":9,"high":10,"low":9,"close":10,"volume":1}]}"#]);
    let requests = [QuoteRequest::plain(DataSource::DxFeed, "HSI:HK")];
    let quotes = venue
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome
        .quotes;
    assert_eq!(quotes["HSI:HK"].previous_day_price, Some(11.0));
}

/// A server that wants a token says `UNAUTHORIZED` on connecting, and again for a bad one.
#[test]
fn a_token_the_server_does_not_take_is_said_to_be_refused() {
    const ASKS: &str = r#"{"type":"AUTH_STATE","channel":0,"state":"UNAUTHORIZED"}"#;
    let aapl = symbol("AAPL");
    let kind = |answers: &[&str]| {
        let (rig, venue) = rig(answers);
        *rig.dxlink.token.lock().unwrap() = Some("wrong".to_owned());
        venue
            .fetch_candles(&CandleRequest::latest(&aapl, Timeframe::DAY_1, 10))
            .unwrap_err()
            .kind
    };
    assert_eq!(kind(&[ASKS, ASKS]), ErrorKind::Unauthorized);
    assert_eq!(
        kind(&[r#"{"type":"ERROR","channel":0,"error":"UNAUTHORIZED","message":"no"}"#]),
        ErrorKind::Unauthorized
    );
    assert_eq!(kind(&[ASKS]), ErrorKind::NoData, "asked once is no refusal");
}

#[test]
fn an_older_page_whose_snapshot_was_cut_off_is_an_error_not_the_end_of_history() {
    // One candle newer than the page asked for, and no end of the snapshot.
    let (_, venue) = rig(&[r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Candle","eventSymbol":"AAPL{=d}","eventFlags":4,"time":1794700800000,"open":2,"high":4,"low":1,"close":3,"volume":10}]}"#]);
    let aapl = symbol("AAPL");
    let older = venue.fetch_candles(&CandleRequest::between(
        &aapl,
        Timeframe::DAY_1,
        0,
        1_794_000_000_000,
        100,
    ));
    assert_eq!(older.unwrap_err().kind, ErrorKind::TerminalClosed);
}

#[test]
fn watchlist_prices_stream_as_trades() {
    let (rig, venue) = rig(&[]);
    let (session, parse) = QuoteStream::open(&venue, &[symbol("AAPL"), symbol("SPX")]);
    let asked = session.subscribe.join("\n");
    assert!(
        asked.contains(r#""type":"Trade""#) && asked.contains("SPX"),
        "{asked}"
    );
    let ticks = parse(
        r#"{"type":"FEED_DATA","channel":1,"data":[
        {"eventType":"Trade","eventSymbol":"AAPL","price":11,"time":1794830300000},
        {"eventType":"Trade","eventSymbol":"SPX","price":"NaN","time":0}]}"#,
    );
    assert_eq!(ticks.len(), 1);
    assert_eq!(
        (ticks[0].product_id.as_str(), ticks[0].quote.price),
        ("AAPL", 11.0)
    );
    assert!(venue.available());
    *rig.dxlink.off.lock().unwrap() = true;
    assert!(!venue.available());
}
