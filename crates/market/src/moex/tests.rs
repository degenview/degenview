//! The exchange's wire shapes read back from recorded answers (candles on the Moscow clock, the
//! board's listing, its market data) and the requests the paged candle fetch actually sends.

use super::Moex;
use super::catalog::parse_instruments;
use super::quotes::parse_quotes;
use super::wire::{instant, parse_candles};
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::ports::http::Error as HttpError;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{Order, SymbolSearch};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const HOUR: i64 = 3_600_000;
/// Monday 2026-12-14 00:00 UTC.
const MONDAY: i64 = 1_797_206_400_000;

fn venue(rig: &Rig) -> Moex {
    Moex::new(&rig.context())
}

/// A `candles` answer of one candle per given (begin, close) pair.
fn answer(rows: &[(&str, f64)]) -> String {
    let data: Vec<String> = rows
        .iter()
        .map(|(begin, close)| {
            format!(r#"[{close}, {close}, {close}, {close}, 1000.5, 20, "{begin}", "{begin}"]"#)
        })
        .collect();
    format!(
        r#"{{"candles": {{"columns": ["open", "close", "high", "low", "value", "volume", "begin", "end"], "data": [{}]}}}}"#,
        data.join(",")
    )
}

const EMPTY_BORDERS: &str =
    r#"{"borders": {"columns": ["begin", "end", "interval", "board_group_id"], "data": []}}"#;

fn borders(begin: &str) -> String {
    format!(
        r#"{{"borders": {{"columns": ["begin", "end", "interval", "board_group_id"], "data": [["{begin}", "2026-12-15 15:59:59", 1, 57], ["{begin}", "2026-12-15 15:36:32", 60, 57]]}}}}"#
    )
}

#[test]
fn a_time_is_read_on_the_moscow_clock() {
    assert_eq!(instant("2026-12-14 06:00:00"), Some(MONDAY + 3 * HOUR));
    // Summer time for good, 2012: Moscow was four hours ahead.
    assert_eq!(instant("2012-07-02 10:00:00"), Some(1_341_208_800_000));
    assert_eq!(instant("not a time"), None);
}

#[test]
fn a_candle_opens_at_its_begin_and_a_days_at_the_moscow_midnight() {
    let hours = parse_candles(
        &answer(&[("2026-12-14 06:00:00", 276.18)]),
        Timeframe::HOUR_1,
    )
    .expect("candles");
    assert_eq!(hours.candles[0].open_time, MONDAY + 3 * HOUR);
    assert_eq!(hours.candles[0].close_time, MONDAY + 4 * HOUR - 1);
    assert_eq!(hours.candles[0].volume, 20.0);

    let days = parse_candles(&answer(&[("2026-12-14 00:00:00", 276.0)]), Timeframe::DAY_1)
        .expect("candles");
    assert_eq!(days.candles[0].open_time, MONDAY - 3 * HOUR);
    assert_eq!(days.candles[0].close_time, MONDAY + 21 * HOUR - 1);
}

#[test]
fn a_week_a_month_and_a_quarter_are_cut_on_the_calendar() {
    let week = parse_candles(
        &answer(&[("2026-12-14 00:00:00", 276.0)]),
        Timeframe::WEEK_1,
    )
    .expect("candles");
    assert_eq!(
        week.candles[0].close_time - week.candles[0].open_time,
        7 * 24 * HOUR - 1
    );
    let month = parse_candles(
        &answer(&[("2026-11-01 00:00:00", 276.0)]),
        Timeframe::MONTH_1,
    )
    .expect("candles");
    assert_eq!(
        month.candles[0].close_time - month.candles[0].open_time,
        30 * 24 * HOUR - 1
    );
    let quarter = parse_candles(
        &answer(&[("2026-10-01 00:00:00", 276.0)]),
        Timeframe::MONTH_3,
    )
    .expect("candles");
    assert_eq!(
        quarter.candles[0].close_time - quarter.candles[0].open_time,
        92 * 24 * HOUR - 1
    );
}

#[test]
fn a_row_with_no_close_is_left_out_and_a_missing_price_is_the_close() {
    let body = r#"{"candles": {"columns": ["open", "close", "high", "low", "value", "volume", "begin", "end"], "data": [
        [null, null, null, null, 0, 0, "2026-12-14 06:00:00", "2026-12-14 06:59:59"],
        [null, 10.5, null, 10.0, 1, null, "2026-12-14 07:00:00", "2026-12-14 07:59:59"]
    ]}}"#;
    let page = parse_candles(body, Timeframe::HOUR_1).expect("candles");
    assert_eq!(page.rows, 2, "the page was two rows long");
    assert_eq!(page.candles.len(), 1);
    let candle = &page.candles[0];
    assert_eq!(
        (candle.open, candle.high, candle.low, candle.close),
        (10.5, 10.5, 10.0, 10.5)
    );
    assert_eq!(candle.volume, 0.0);
}

#[test]
fn an_answer_with_no_candles_table_is_an_empty_page() {
    for body in ["{}", r#"{"candles": {"columns": [], "data": []}}"#] {
        let page = parse_candles(body, Timeframe::HOUR_1).expect("candles");
        assert!(page.candles.is_empty(), "{body}");
        assert_eq!(page.rows, 0);
    }
    assert!(matches!(
        parse_candles("<html>", Timeframe::HOUR_1)
            .err()
            .map(|e| e.kind),
        Some(ErrorKind::Malformed(_))
    ));
}

#[test]
fn the_newest_candles_are_a_window_ending_after_now_with_no_till() {
    let rig = Rig::new();
    rig.http.on(
        "/candles.json",
        &answer(&[
            ("2026-12-14 07:00:00", 1.0),
            ("2026-12-14 08:00:00", 2.0),
            ("2026-12-14 09:00:00", 3.0),
        ]),
    );
    let symbol = VenueSymbol::new(DataSource::Moex, "sber");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 3))
        .expect("candles");
    assert_eq!(candles.len(), 3);
    assert_eq!(candles[2].close, 3.0);
    let urls = rig.http.urls();
    assert_eq!(urls.len(), 1, "{urls:?}");
    assert!(
        urls[0].starts_with(
            "https://iss.moex.com/iss/engines/stock/markets/shares/securities/SBER/candles.json?"
        ),
        "{}",
        urls[0]
    );
    assert!(urls[0].contains("interval=60"), "{}", urls[0]);
    assert!(urls[0].contains("&from="), "{}", urls[0]);
    assert!(!urls[0].contains("till="), "{}", urls[0]);
    assert!(urls[0].contains("start=0"), "{}", urls[0]);
}

#[test]
fn a_full_page_asks_for_the_next_one_by_its_offset() {
    let rig = Rig::new();
    let first: Vec<(String, f64)> = (0..500)
        .map(|n| {
            (
                format!("2026-12-11 {:02}:{:02}:00", 10 + n / 60, n % 60),
                1.0,
            )
        })
        .collect();
    let rows: Vec<(&str, f64)> = first.iter().map(|(b, c)| (b.as_str(), *c)).collect();
    rig.http.on("start=0", &answer(&rows));
    rig.http.on(
        "start=500",
        &answer(&[("2026-12-11 18:20:00", 9.0), ("2026-12-11 18:21:00", 9.5)]),
    );
    let symbol = VenueSymbol::new(DataSource::Moex, "SBER");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 502))
        .expect("candles");
    assert_eq!(candles.len(), 502);
    assert_eq!(candles[501].close, 9.5);
    assert_eq!(rig.http.urls().len(), 2);
}

#[test]
fn a_window_that_comes_up_short_reads_further_back_until_the_history_begins() {
    let rig = Rig::new();
    rig.http
        .on("/candles.json", &answer(&[("2026-12-14 09:00:00", 5.0)]));
    rig.http
        .on("/candleborders.json", &borders("2011-11-17 10:00:00"));
    rig.http.on(
        "/candles.json",
        &answer(&[
            ("2026-12-08 07:00:00", 1.0),
            ("2026-12-08 08:00:00", 2.0),
            ("2026-12-08 09:00:00", 3.0),
        ]),
    );
    let symbol = VenueSymbol::new(DataSource::Moex, "SBER");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 4))
        .expect("candles");
    let closes: Vec<f64> = candles.iter().map(|c| c.close).collect();
    assert_eq!(closes, [1.0, 2.0, 3.0, 5.0]);
    let urls = rig.http.urls();
    assert!(urls[1].contains("candleborders.json"), "{urls:?}");
    assert!(
        urls[2].contains("till="),
        "the older window ends where the first began: {urls:?}"
    );
}

#[test]
fn a_security_the_exchange_does_not_list_is_an_unknown_market() {
    let rig = Rig::new();
    rig.http.on("/candles.json", &answer(&[]));
    rig.http.on("/candleborders.json", EMPTY_BORDERS);
    let symbol = VenueSymbol::new(DataSource::Moex, "NOPE");
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 3))
        .expect_err("unknown");
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

#[test]
fn a_cursor_asks_for_the_second_before_it_and_drops_a_candle_that_opens_on_it() {
    let rig = Rig::new();
    let cursor = MONDAY + 4 * HOUR; // 07:00 on the Moscow clock
    rig.http.on(
        "/candles.json",
        &answer(&[
            ("2026-12-14 05:00:00", 1.0),
            ("2026-12-14 06:00:00", 2.0),
            ("2026-12-14 07:00:00", 3.0),
        ]),
    );
    let symbol = VenueSymbol::new(DataSource::Moex, "SBER");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::HOUR_1,
            0,
            cursor,
            2,
        ))
        .expect("candles");
    let closes: Vec<f64> = candles.iter().map(|c| c.close).collect();
    assert_eq!(
        closes,
        [1.0, 2.0],
        "the candle that opens on the cursor is left out"
    );
    let url = &rig.http.urls()[0];
    assert!(url.contains("till=2026-12-14%2006:59:59"), "{url}");
}

#[test]
fn a_window_before_the_exchanges_history_is_empty_without_a_request() {
    let rig = Rig::new();
    let symbol = VenueSymbol::new(DataSource::Moex, "SBER");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            946_684_800_000,
            10,
        ))
        .expect("candles");
    assert!(candles.is_empty());
    assert!(rig.http.urls().is_empty());
}

#[test]
fn a_rate_limit_and_a_busy_service_are_told_as_such() {
    let rig = Rig::new();
    rig.http.on_raw("/candles.json", 429, "busy", &[]);
    let symbol = VenueSymbol::new(DataSource::Moex, "SBER");
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 3))
        .expect_err("rate limited");
    assert_eq!(error.kind, ErrorKind::RateLimited);

    let rig = Rig::new();
    rig.http
        .fail("/candles.json", HttpError::Network("reset".into()));
    rig.http
        .fail("/candles.json", HttpError::Network("reset".into()));
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 3))
        .expect_err("down");
    assert!(error.is_transient());
}

const BOARD: &str = r#"{"securities": {"columns": ["SECID", "SHORTNAME", "SECNAME", "LATNAME", "INSTRID"], "data": [
    ["SBER", "Сбербанк", "Сбербанк России ПАО ао", "Sberbank", "EQIN"],
    ["SBERP", "Сбербанк-п", "Сбербанк России ПАО ап", "Sberbank P", "EQIN"],
    ["GMKN", "ГМКНорНик", "ПАО ГМК \"Норильский никель\"", null, "EQIN"],
    ["TMOS", "TMOS ETF", "БПИФ Т-КАПИТАЛ ИНДЕКС МОСБИРЖИ", "TMOS ETF T-CAPITAL IMOEX RUB", "IFTF"],
    ["RU0005418747", "Fund-1 IP", "Фонд-1", "Fund-1 IP", "IFA1"],
    ["SBER", "Сбербанк", "duplicate", "Sberbank", "EQIN"],
    [null, "x", "y", "z", "EQIN"]
]}}"#;

#[test]
fn the_board_lists_shares_and_funds_once_under_the_latin_name_or_failing_that_the_short_one() {
    let listed = parse_instruments(BOARD).expect("listing");
    let hits: Vec<String> = listed.iter().map(|i| i.hit().symbol).collect();
    assert_eq!(
        hits,
        [
            "SBER — Sberbank",
            "SBERP — Sberbank P",
            "GMKN — ГМКНорНик",
            "TMOS — TMOS ETF T-CAPITAL IMOEX RUB"
        ],
        "open mutual funds are left out"
    );
    let funds: Vec<bool> = listed.iter().map(|i| i.hit().etf).collect();
    assert_eq!(funds, [false, false, false, true]);
    assert!(parse_instruments("{}").is_err());
    assert!(parse_instruments("[]").is_err());
}

#[test]
fn a_search_reads_tickers_and_every_name_in_either_alphabet() {
    let rig = Rig::new();
    rig.http.on("/securities.json", BOARD);
    let moex = venue(&rig);
    let tickers = |query: &str| -> Vec<String> {
        moex.search_tickers(query)
            .expect("search")
            .hits
            .into_iter()
            .map(|hit| hit.symbol)
            .collect()
    };
    assert_eq!(tickers("sber").len(), 2, "both Sberbank securities");
    assert_eq!(tickers("сбербанк").len(), 2, "by the Russian name");
    assert_eq!(tickers("норильский"), ["GMKN — ГМКНорНик"]);
    assert_eq!(tickers("gmkn"), ["GMKN — ГМКНорНик"]);
    assert!(tickers("zzz").is_empty());
    assert!(tickers("  ").is_empty());
    let found = moex.search_tickers("sber").expect("search");
    assert!(matches!(found.order, Order::Ranked { .. }));
    assert_eq!(rig.http.urls().len(), 1, "one download serves every search");
    assert!(rig.http.urls()[0].contains("/boards/TQBR/securities.json"));
}

#[test]
fn a_ticker_is_named_by_the_listing() {
    let rig = Rig::new();
    rig.http.on("/securities.json", BOARD);
    let moex = venue(&rig);
    let listing = moex.stock_listing("sber").expect("list").expect("listed");
    assert_eq!(listing.company, "Sberbank");
    assert_eq!(listing.exchange.as_deref(), Some("MOEX"));
    assert!(moex.stock_listing("NOPE").expect("list").is_none());
}

const MARKET_DATA: &str = r#"{
  "securities": {"columns": ["SECID", "PREVPRICE"], "data": [["SBER", 276.16], ["GAZP", 93.72], ["QUIET", 10.0]]},
  "marketdata": {"columns": ["SECID", "LAST", "LCLOSEPRICE", "VALTODAY", "TRADINGSTATUS"], "data": [
    ["SBER", 276.49, null, 4579950076, "T"],
    ["GAZP", null, 92.5, 3299121250, "N"],
    ["QUIET", null, null, 0, "N"],
    ["DEAD", null, null, null, "N"]
  ]}
}"#;

#[test]
fn a_quote_is_the_last_price_against_the_previous_one_and_falls_back_to_the_close() {
    let quotes = parse_quotes(MARKET_DATA).expect("quotes");
    let sber = &quotes["SBER"];
    assert_eq!(sber.price, 276.49);
    assert_eq!(sber.previous_day_price, Some(276.16));
    assert_eq!(sber.volume_24h, Some(4_579_950_076.0));
    assert!(!sber.market_closed);
    let gazp = &quotes["GAZP"];
    assert_eq!(gazp.price, 92.5, "no trade today: the last close");
    assert!(gazp.market_closed);
    assert_eq!(
        quotes["QUIET"].price, 10.0,
        "nothing else: the previous price"
    );
    assert_eq!(quotes["QUIET"].volume_24h, None);
    assert!(!quotes.contains_key("DEAD"), "no price at all");
    assert!(parse_quotes("{}").is_err());
}

#[test]
fn a_round_names_the_markets_it_asks_for_and_refuses_those_the_board_leaves_out() {
    let rig = Rig::new();
    rig.http.on("/boards/TQBR/securities.json", MARKET_DATA);
    let asked = [
        QuoteRequest::plain(DataSource::Moex, "sber"),
        QuoteRequest::plain(DataSource::Moex, "GONE"),
    ];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("round");
    assert!(fetched.outcome.quotes.contains_key("SBER"));
    assert!(fetched.outcome.rejected.contains("GONE"));
    assert!(fetched.outcome.complete);
    let url = &rig.http.urls()[0];
    assert!(url.contains("securities=SBER,GONE"), "{url}");
    assert_eq!(venue(&rig).batch_size(Market::Spot), 100);
}

#[test]
fn a_failed_round_marks_its_symbols_failed_not_unknown() {
    let rig = Rig::new();
    rig.http.fail(
        "/boards/TQBR/securities.json",
        HttpError::Network("down".into()),
    );
    let asked = [QuoteRequest::plain(DataSource::Moex, "SBER")];
    let fetched = venue(&rig)
        .fetch_quotes(Market::Spot, &asked)
        .expect("round");
    assert!(fetched.outcome.quotes.is_empty());
    assert!(fetched.outcome.rejected.is_empty());
    assert_eq!(fetched.outcome.failed.len(), 1);
}
