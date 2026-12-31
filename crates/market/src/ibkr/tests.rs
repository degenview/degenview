//! Interactive Brokers' venue against a fake program: the questions it asks and how it reads
//! the answers.

use super::Ibkr;
use crate::error::ErrorKind;
use crate::kline_endpoint::KlineEndpoint;
use crate::ports::fakes::{GatewayAsked, Rig};
use crate::ports::gateway::{Bar, Error, OptionMark, Price, Share, Stamp};
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::options::{OptionChains, OptionQuote};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{NAME_SEPARATOR, SymbolSearch};
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::cme::{self, Listed, Month};
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const MINUTE: i64 = 60_000;
/// 09:30 New York on Friday 2026-11-13, the session's open.
const OPEN: i64 = 1_794_580_200_000;
/// Friday 2026-11-13 as days since 1970.
const FRIDAY: i64 = 20_770;
const DAY_MS: i64 = 86_400_000;
const HOUR: i64 = 60 * MINUTE;

fn venue(rig: &Rig) -> Ibkr {
    Ibkr::new(&rig.context())
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Ibkr, text)
}

fn bar(stamp: Stamp, price: f64) -> Bar {
    Bar {
        stamp,
        open: price,
        high: price + 1.0,
        low: price - 1.0,
        close: price + 0.5,
        volume: Some(100.0),
    }
}

fn minute_bars(first_ms: i64, step_minutes: i64, count: usize) -> Vec<Bar> {
    (0..count)
        .map(|index| {
            bar(
                Stamp::Instant(first_ms + index as i64 * step_minutes * MINUTE),
                100.0 + index as f64,
            )
        })
        .collect()
}

fn share(ticker: &str, name: &str, exchange: &str, currency: &str, fund: bool) -> Share {
    Share {
        ticker: ticker.to_owned(),
        name: name.to_owned(),
        exchange: exchange.to_owned(),
        currency: currency.to_owned(),
        fund,
    }
}

#[test]
fn the_newest_minute_bars_are_asked_by_the_name_tws_writes_and_come_back_as_candles() {
    let rig = Rig::new();
    rig.gateway.answer_bars(minute_bars(OPEN, 1, 3));
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &symbol("BRK.B"),
            Timeframe::MINUTE_1,
            3,
        ))
        .unwrap();
    // A share class is a dot in the app and a space to TWS.
    assert_eq!(
        rig.gateway.asked()[0],
        GatewayAsked::Bars {
            ticker: "BRK B".to_owned(),
            length: Timeframe::MINUTE_1,
            before_ms: None,
            // The session's grid asks for three times the bars the chart shows.
            count: 9,
        }
    );
    assert_eq!(
        candles
            .iter()
            .map(|candle| candle.open_time)
            .collect::<Vec<_>>(),
        [OPEN, OPEN + MINUTE, OPEN + 2 * MINUTE]
    );
    assert_eq!(candles[0].close_time, OPEN + MINUTE - 1);
    assert_eq!(
        (candles[0].open, candles[0].close, candles[0].volume),
        (100.0, 100.5, 100.0)
    );
}

#[test]
fn a_day_is_put_at_the_utc_midnight_of_its_trading_date() {
    let rig = Rig::new();
    rig.gateway.answer_bars(vec![
        bar(Stamp::Day(FRIDAY - 1), 10.0),
        bar(Stamp::Day(FRIDAY), 11.0),
    ]);
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 2))
        .unwrap();
    assert_eq!(candles[1].open_time, FRIDAY * DAY_MS);
    assert_eq!(candles[1].close_time, (FRIDAY + 1) * DAY_MS - 1);
}

#[test]
fn a_length_it_does_not_serve_itself_folds_from_the_half_hours_of_the_session() {
    let rig = Rig::new();
    // Eight half hours from the open are four hours (09:30, 10:30, 11:30, 12:30); the newest two
    // are asked for.
    rig.gateway.answer_bars(minute_bars(OPEN, 30, 8));
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &symbol("AAPL"),
            Timeframe::HOUR_1,
            2,
        ))
        .unwrap();
    assert!(matches!(
        rig.gateway.asked()[0],
        GatewayAsked::Bars {
            length: Timeframe::MINUTE_30,
            ..
        }
    ));
    assert_eq!(
        candles
            .iter()
            .map(|candle| candle.open_time)
            .collect::<Vec<_>>(),
        [OPEN + 120 * MINUTE, OPEN + 180 * MINUTE]
    );
    // The hour is its two half hours: the first's open, the second's close, the volumes added.
    assert_eq!(candles[0].open, 104.0);
    assert_eq!(candles[0].close, 105.5);
    assert_eq!(candles[0].volume, 200.0);
}

#[test]
fn an_older_page_asks_for_the_bars_before_what_is_held_and_keeps_only_those() {
    let rig = Rig::new();
    // The program answers more than was asked, and some of it not older than the cursor.
    rig.gateway.answer_bars(minute_bars(OPEN, 1, 6));
    let page = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol("AAPL"),
            Timeframe::MINUTE_1,
            0,
            OPEN + 4 * MINUTE,
            3,
        ))
        .unwrap();
    assert!(matches!(
        rig.gateway.asked()[0],
        GatewayAsked::Bars {
            before_ms: Some(before),
            ..
        } if before == OPEN + 4 * MINUTE
    ));
    // The newest three that open before the cursor.
    assert_eq!(
        page.iter()
            .map(|candle| candle.open_time)
            .collect::<Vec<_>>(),
        [OPEN + MINUTE, OPEN + 2 * MINUTE, OPEN + 3 * MINUTE]
    );
}

#[test]
fn a_short_page_is_the_start_of_the_history_and_no_data_before_it_is_not_a_failure() {
    let rig = Rig::new();
    rig.gateway.answer_bars(minute_bars(OPEN, 1, 2));
    let page = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol("AAPL"),
            Timeframe::MINUTE_1,
            0,
            OPEN + 5 * MINUTE,
            10,
        ))
        .unwrap();
    // Two bars of ten asked for: nothing is asked for again.
    assert_eq!(page.len(), 2);
    assert_eq!(rig.gateway.asked().len(), 1);

    let rig = Rig::new();
    rig.gateway.fail_bars(Error::Refused {
        code: 162,
        message: "Historical Market Data Service error message:HMDS query returned no data"
            .to_owned(),
    });
    let older = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol("AAPL"),
            Timeframe::MINUTE_1,
            0,
            OPEN,
            10,
        ))
        .unwrap();
    assert!(older.is_empty());
}

#[test]
fn what_the_program_refuses_is_told_by_kind() {
    let kind = |error: Error| {
        let rig = Rig::new();
        rig.gateway.fail_bars(error);
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
            .unwrap_err()
            .kind
    };
    let refused = |code, message: &str| Error::Refused {
        code,
        message: message.to_owned(),
    };
    assert_eq!(
        kind(refused(200, "No security definition has been found")),
        ErrorKind::UnknownSymbol
    );
    assert_eq!(
        kind(refused(354, "Requested market data is not subscribed")),
        ErrorKind::NotInPlan
    );
    assert_eq!(
        kind(refused(
            10167,
            "Requested market data is not subscribed. Displaying delayed"
        )),
        ErrorKind::NotInPlan
    );
    assert_eq!(
        kind(refused(
            162,
            "Historical Market Data Service error message: pacing violation"
        )),
        ErrorKind::RateLimited
    );
    assert_eq!(
        kind(refused(
            162,
            "Historical Market Data Service error message:HMDS query returned no data"
        )),
        ErrorKind::NoData
    );
    assert_eq!(
        kind(refused(321, "Error validating request")),
        ErrorKind::Refused(Some("Error validating request".to_owned()))
    );
    assert_eq!(
        kind(Error::NotRunning("127.0.0.1:7497".to_owned())),
        ErrorKind::NotListening
    );
    assert_eq!(kind(Error::Disconnected), ErrorKind::SignedOut);
    assert_eq!(kind(Error::TimedOut), ErrorKind::Interrupted);
    // The program is started and signed in by the person, so a later round may find it.
    let rig = Rig::new();
    rig.gateway.fail_bars(Error::NotRunning(String::new()));
    let error = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
        .unwrap_err();
    assert!(error.is_transient());
    assert_eq!(error.kind.scope(), crate::error::Scope::Source);
}

#[test]
fn a_search_keeps_the_us_listings_priced_in_dollars_and_marks_the_funds() {
    let rig = Rig::new();
    rig.gateway.answer_shares(vec![
        share("AAPL", "APPLE INC", "NASDAQ", "USD", false),
        share("SPY", "SPDR S&P 500 ETF TRUST", "ARCA", "USD", true),
        share("BRK B", "BERKSHIRE HATHAWAY INC-CL B", "NYSE", "USD", false),
        // Listed elsewhere, or in another currency, or over the counter: not this source's markets.
        share("AAPL", "APPLE INC", "MEXI", "MXN", false),
        share("APC", "APPLE INC", "IBIS", "EUR", false),
        share("APLE", "APPLE HOSPITALITY", "PINK", "USD", false),
    ]);
    let found = venue(&rig).search_tickers(" apple ").unwrap();
    assert_eq!(
        rig.gateway.asked(),
        [GatewayAsked::Search("apple".to_owned())]
    );
    let hits: Vec<_> = found
        .hits
        .iter()
        .map(|hit| (hit.symbol.as_str(), hit.full_symbol.as_str(), hit.etf))
        .collect();
    assert_eq!(
        hits,
        [
            // The names are as the program lists them, in capitals.
            (&*format!("AAPL{NAME_SEPARATOR}APPLE INC"), "AAPL", false),
            (
                &*format!("SPY{NAME_SEPARATOR}SPDR S&P 500 ETF TRUST"),
                "SPY",
                true
            ),
            (
                &*format!("BRK.B{NAME_SEPARATOR}BERKSHIRE HATHAWAY INC-CL B"),
                "BRK.B",
                false
            ),
        ]
    );
    assert!(found.hits.iter().all(|hit| hit.source == DataSource::Ibkr));
}

#[test]
fn a_class_share_is_searched_as_the_program_spells_it_whatever_the_person_typed() {
    for (typed, asked) in [("BRK.B", "BRK B"), ("brk-b", "brk b"), (" BRK/B ", "BRK B")] {
        let rig = Rig::new();
        rig.gateway.answer_shares(vec![share(
            "BRK B",
            "BERKSHIRE HATHAWAY INC-CL B",
            "NYSE",
            "USD",
            false,
        )]);
        let found = venue(&rig).search_tickers(typed).unwrap();
        assert_eq!(
            rig.gateway.asked(),
            [GatewayAsked::Search(asked.to_owned())],
            "{typed}"
        );
        assert_eq!(found.hits[0].full_symbol, "BRK.B");
    }
}

#[test]
fn an_empty_search_asks_the_program_nothing() {
    let rig = Rig::new();
    assert!(venue(&rig).search_tickers("  ").unwrap().hits.is_empty());
    assert!(rig.gateway.asked().is_empty());
}

#[test]
fn a_watchlist_round_is_one_question_and_a_share_without_a_price_is_left_out() {
    let rig = Rig::new();
    rig.gateway.answer_prices(vec![
        Price {
            ticker: "AAPL".to_owned(),
            last: 200.0,
            previous_close: Some(198.0),
            at_ms: OPEN,
            closed: false,
        },
        Price {
            ticker: "BRK B".to_owned(),
            last: 450.0,
            previous_close: None,
            at_ms: OPEN,
            closed: true,
        },
    ]);
    let requests =
        ["AAPL", "BRK.B", "NOPE"].map(|text| QuoteRequest::plain(DataSource::Ibkr, text));
    let fetched = venue(&rig).fetch_quotes(Market::Spot, &requests).unwrap();
    assert_eq!(
        rig.gateway.asked(),
        [GatewayAsked::Prices(vec![
            "AAPL".to_owned(),
            "BRK B".to_owned(),
            "NOPE".to_owned()
        ])]
    );
    let quotes = fetched.outcome.quotes;
    assert_eq!(quotes.len(), 2);
    assert_eq!(quotes["AAPL"].price, 200.0);
    assert_eq!(quotes["AAPL"].previous_day_price, Some(198.0));
    assert!(!quotes["AAPL"].market_closed);
    assert!(quotes["BRK.B"].market_closed);
    assert_eq!(quotes["BRK.B"].timestamp_ms, Some(OPEN));
}

#[test]
fn a_program_that_is_not_running_fails_the_round_for_the_venue() {
    let rig = Rig::new();
    rig.gateway
        .fail_prices(Error::NotRunning("127.0.0.1:7497".to_owned()));
    let error = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Ibkr, "AAPL")],
        )
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::NotListening);
}

#[test]
fn a_chain_lists_every_strike_and_marks_those_near_the_price() {
    let rig = Rig::new();
    // Twenty-five strikes, calls and puts: more than are marked.
    let contracts: Vec<String> = (0..25)
        .flat_map(|step| {
            ["C", "P"].map(|right| format!("AAPL261218{right}{:08}", (100 + step * 10) * 1000))
        })
        .collect();
    let listed: Vec<&str> = contracts.iter().map(String::as_str).collect();
    let mark = |symbol: &str| OptionMark {
        symbol: symbol.to_owned(),
        bid: Some(1.0),
        ask: Some(1.2),
        ..OptionMark::default()
    };
    rig.gateway
        .list_options(
            // The first ended the day before.
            vec![20_769, 20_805, 20_833],
            &listed,
            listed.iter().map(|s| mark(s)).collect(),
        )
        .answer_prices(vec![Price {
            ticker: "AAPL".to_owned(),
            last: 220.5,
            previous_close: None,
            at_ms: OPEN,
            closed: false,
        }]);

    let chain = venue(&rig).fetch_option_chain("aapl", None).expect("chain");

    assert_eq!(chain.expiry, Some(20_805), "the soonest date");
    assert_eq!(chain.expiries, [20_805, 20_833]);
    assert_eq!(chain.underlying_price, Some(220.5));
    assert_eq!((chain.calls.len(), chain.puts.len()), (25, 25));
    assert!(
        chain
            .calls
            .windows(2)
            .all(|two| two[0].strike < two[1].strike)
    );
    let marked: Vec<f64> = chain
        .calls
        .iter()
        .filter(|quote| quote.bid.is_some())
        .map(|quote| quote.strike)
        .collect();
    assert_eq!(marked.len(), 20);
    assert_eq!((marked[0], marked[19]), (130.0, 320.0));
    let at = |strike: f64| move |quote: &&OptionQuote| quote.strike == strike;
    assert!(chain.calls.iter().find(at(200.0)).unwrap().in_the_money);
    assert!(!chain.puts.iter().find(at(200.0)).unwrap().in_the_money);
}

#[test]
fn a_whole_contract_symbol_is_found_without_a_symbol_search() {
    let rig = Rig::new();
    let found = venue(&rig)
        .search_tickers("aapl261218c00200000")
        .expect("search");
    let hit = &found.hits[0];
    assert_eq!(hit.full_symbol, "AAPL261218C00200000");
    assert!(rig.gateway.asked().is_empty());
}

/// An option's symbol drops the space of `BRK B`, so the chain of a charted contract asks for
/// `BRKB`.
#[test]
fn the_chain_of_a_class_share_is_found_from_its_option_root() {
    let rig = Rig::default();
    rig.gateway
        .list_options(vec![20_805], &["BRKB270115C00470000"], Vec::new())
        .list_options_only_for("BRK B");

    let chain = venue(&rig).fetch_option_chain("BRKB", None).expect("chain");

    assert_eq!(chain.underlying, "BRK.B");
    assert_eq!(chain.calls.len(), 1);
}

/// Days since 1970 of 2026-09-18, the day the September `ES` expires.
const SEPTEMBER_EXPIRY: i64 = 20_714;

fn es_months(rig: &Rig) {
    let listed = |month: u8, year: u16, day: i64| Listed {
        month: Month { year, month },
        last_trade_day: day,
    };
    rig.gateway.list_futures(
        "ES",
        vec![
            listed(9, 2026, SEPTEMBER_EXPIRY),
            listed(12, 2026, SEPTEMBER_EXPIRY + 91),
            listed(3, 2027, SEPTEMBER_EXPIRY + 182),
        ],
    );
}

fn day_bars(days: &[i64]) -> Vec<Bar> {
    days.iter()
        .map(|&day| bar(Stamp::Day(day), 100.0))
        .collect()
}

#[test]
fn a_front_month_is_cut_from_the_months_that_were_in_front() {
    let rig = Rig::new();
    es_months(&rig);
    // December is in front from three sessions before September expires.
    let roll = SEPTEMBER_EXPIRY - 3;
    // December's own bars from before it took over are not the front month's.
    rig.gateway
        .answer_bars(day_bars(&[roll - 1, roll, roll + 1]))
        .answer_bars(day_bars(&[roll - 4, roll - 1]));
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol("ES1!"), Timeframe::DAY_1, 4))
        .unwrap();
    assert_eq!(
        candles
            .iter()
            .map(|candle| candle.open_time / DAY_MS)
            .collect::<Vec<_>>(),
        [roll - 4, roll - 1, roll, roll + 1]
    );
    let asked: Vec<(String, Option<i64>)> = rig
        .gateway
        .asked()
        .into_iter()
        .filter_map(|asked| match asked {
            GatewayAsked::Bars {
                ticker, before_ms, ..
            } => Some((ticker, before_ms)),
            _ => None,
        })
        .collect();
    // The month in front streams its newest; the one before stops at the roll.
    assert_eq!(
        asked,
        [
            ("ESZ2026".to_owned(), None),
            ("ESU2026".to_owned(), Some(roll * DAY_MS)),
        ]
    );
}

#[test]
fn a_front_month_is_quoted_as_the_month_it_is_today() {
    let rig = Rig::new();
    es_months(&rig);
    rig.gateway.answer_prices(vec![Price {
        ticker: "ESZ2026".to_owned(),
        last: 6_000.25,
        previous_close: Some(5_990.0),
        at_ms: Rig::NOON,
        closed: false,
    }]);
    let fetched = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Ibkr, "ES1!")],
        )
        .unwrap();
    assert_eq!(
        rig.gateway.asked()[0],
        GatewayAsked::Prices(vec!["ESZ2026".to_owned()])
    );
    assert_eq!(fetched.outcome.quotes["ES1!"].price, 6_000.25);
}

#[test]
fn a_root_finds_its_front_month_and_the_coming_ones_beside_the_share() {
    let rig = Rig::new();
    es_months(&rig);
    rig.gateway
        .answer_shares(vec![share("ES", "EVERSOURCE ENERGY", "NYSE", "USD", false)]);
    let found = venue(&rig).search_tickers("es").unwrap();
    let ids: Vec<&str> = found
        .hits
        .iter()
        .map(|hit| hit.full_symbol.as_str())
        .collect();
    assert_eq!(ids, ["ES", "ES1!", "ESZ2026", "ESH2027"]);
}

#[test]
fn a_month_typed_with_a_short_year_is_found_without_a_symbol_search() {
    let rig = Rig::new();
    es_months(&rig);
    let found = venue(&rig).search_tickers("/ESH7").unwrap();
    assert_eq!(found.hits[0].full_symbol, "ESH2027");
    assert!(rig.gateway.asked().is_empty());
}

fn bar_requests(rig: &Rig) -> Vec<(String, Option<i64>)> {
    rig.gateway
        .asked()
        .into_iter()
        .filter_map(|asked| match asked {
            GatewayAsked::Bars {
                ticker, before_ms, ..
            } => Some((ticker, before_ms)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_share_is_still_found_when_the_futures_of_its_ticker_are_not() {
    let rig = Rig::new();
    rig.gateway
        .answer_shares(vec![share("ZM", "ZOOM", "NASDAQ", "USD", false)]);
    let found = venue(&rig).search_tickers("zm").unwrap();
    assert_eq!(found.hits[0].full_symbol, "ZM");
}

#[test]
fn an_expired_month_is_never_asked_past_its_expiry() {
    let rig = Rig::new();
    es_months(&rig);
    let end = (SEPTEMBER_EXPIRY + 1) * DAY_MS;
    rig.gateway
        .answer_bars(day_bars(&[SEPTEMBER_EXPIRY - 1, SEPTEMBER_EXPIRY]));
    let venue = venue(&rig);
    venue
        .page("ESU2026", Timeframe::DAY_1, 2, Some(Rig::NOON))
        .unwrap();
    // And a repeat is answered from what is held: the program refuses it.
    venue
        .page("ESU2026", Timeframe::DAY_1, 2, Some(Rig::NOON))
        .unwrap();
    assert_eq!(bar_requests(&rig), [("ESU2026".to_owned(), Some(end))]);
}

#[test]
fn a_thin_month_is_read_back_to_where_it_took_over() {
    let rig = Rig::new();
    es_months(&rig);
    let roll = SEPTEMBER_EXPIRY - 3;
    // Two answers short of the four asked, the second reaching past the roll.
    rig.gateway
        .answer_bars(day_bars(&[roll + 2]))
        .answer_bars(day_bars(&[roll - 1, roll]));
    let candles = venue(&rig).page("ES1!", Timeframe::DAY_1, 2, None).unwrap();
    let days: Vec<i64> = candles.iter().map(|c| c.open_time / DAY_MS).collect();
    assert_eq!(days, [roll, roll + 2]);
    assert_eq!(
        bar_requests(&rig),
        [
            ("ESZ2026".to_owned(), None),
            ("ESZ2026".to_owned(), Some((roll + 2) * DAY_MS)),
        ]
    );
}

#[test]
fn a_past_answer_of_nothing_is_not_asked_again() {
    let rig = Rig::new();
    es_months(&rig);
    let venue = venue(&rig);
    rig.gateway.fail_bars(Error::Refused {
        code: 162,
        message: "HMDS query returned no data".to_owned(),
    });
    // The second ask wants fewer bars, which the program may count as the same request.
    for limit in [5, 4] {
        let candles = venue
            .page("ESU2026", Timeframe::DAY_1, limit, Some(Rig::NOON))
            .unwrap();
        assert!(candles.is_empty());
    }
    assert_eq!(bar_requests(&rig).len(), 1);
}

#[test]
fn a_window_that_ends_after_now_is_asked_again() {
    let rig = Rig::new();
    es_months(&rig);
    let venue = venue(&rig);
    // A script's window ends where its chart's forming bar does.
    let end = Some(Rig::NOON + 60 * MINUTE);
    rig.gateway.answer_bars(Vec::new()).answer_bars(Vec::new());
    for _ in 0..2 {
        venue.page("ESZ2026", Timeframe::MINUTE_1, 2, end).unwrap();
    }
    let asked = ("ESZ2026".to_owned(), end);
    assert_eq!(bar_requests(&rig), [asked.clone(), asked]);
}

#[test]
fn many_past_windows_do_not_push_each_other_out() {
    let rig = Rig::new();
    es_months(&rig);
    let venue = venue(&rig);
    let ask = |hour: i64| {
        let end = Some(Rig::NOON - hour * 60 * MINUTE);
        venue.page("ESZ2026", Timeframe::MINUTE_1, 2, end).unwrap();
    };
    for _ in 0..101 {
        rig.gateway.answer_bars(Vec::new());
    }
    (1..=100).for_each(ask);
    ask(1);
    assert_eq!(bar_requests(&rig).len(), 100);
}

#[test]
fn a_futures_night_is_part_of_its_intraday_chart() {
    let rig = Rig::new();
    es_months(&rig);
    // 03:00 New York on Friday 2026-11-13, hours before a share opens.
    let night = OPEN - 390 * MINUTE;
    rig.gateway.answer_bars(minute_bars(night, 1, 3));
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &symbol("ESZ2026"),
            Timeframe::MINUTE_1,
            3,
        ))
        .unwrap();
    assert_eq!(candles.len(), 3);
}

/// A small random sequence, the same on every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }
}

/// Bars of `length` for the trading days of each month up to its expiry: one a day, or three in
/// the hours every futures session has, priced by the month. Served as the program does: the newest
/// `count` before the moment asked, fewer for a thin market, never none while there is history.
fn serve_months(rig: &Rig, grid: Grid, months: &[(String, i64)], thin: usize) {
    let months = months.to_vec();
    rig.gateway.serve_bars(move |request| {
        let (index, expiry) = months
            .iter()
            .position(|(id, _)| id == request.ticker)
            .map(|index| (index, months[index].1))
            .ok_or_else(|| Error::Refused {
                code: 200,
                message: "No security definition".to_owned(),
            })?;
        let price = (index + 1) as f64 * 1000.0;
        let mut bars: Vec<(i64, Bar)> = bar_times(grid, request.length, expiry)
            .into_iter()
            .filter(|(time, _)| request.before_ms.is_none_or(|before| *time < before))
            .map(|(time, stamp)| (time, bar(stamp, price)))
            .collect();
        bars.drain(..bars.len().saturating_sub(request.count.min(thin).max(1)));
        Ok(bars.into_iter().map(|(_, bar)| bar).collect())
    });
}

/// When the bars of a month that expires on `expiry` open, oldest first, none after now.
fn bar_times(grid: Grid, length: Timeframe, expiry: i64) -> Vec<(i64, Stamp)> {
    (expiry - 200..=expiry)
        .filter(|day| is_weekday(*day))
        .flat_map(|day| {
            if length == Timeframe::DAY_1 {
                vec![(day * DAY_MS, Stamp::Day(day))]
            } else {
                // The evening before, and twice into the day: inside every futures session.
                [HOUR, 16 * HOUR, 17 * HOUR]
                    .map(|after| grid.session_start_ms(day) + after)
                    .map(|time| (time, Stamp::Instant(time)))
                    .to_vec()
            }
        })
        .filter(|(time, _)| *time <= Rig::NOON)
        .collect()
}

/// 1970-01-01 was a Thursday.
fn is_weekday(day: i64) -> bool {
    (day + 3).rem_euclid(7) < 5
}

/// The front month, read a page of any size at a time back to its start, is every bar once, each
/// from the one month in front of it; and a page before any moment is the end of that history.
#[test]
fn a_front_month_paged_at_random_has_no_hole_and_no_bar_twice() {
    let mut dice = Dice(7);
    // Quarterly, monthly, delivery-rolled and grain products.
    for root in ["ES", "CL", "GC", "ZC"] {
        let (product, _) = cme::parse(&format!("{root}1!")).expect("a product");
        let grid = product.contract.grid;
        let listed: Vec<Listed> = (2025u16..=2027)
            .flat_map(|year| (1u8..=12).map(move |month| Month { year, month }))
            .filter(|month| product.cycle.contains(month.code()))
            .map(|month| Listed {
                month,
                last_trade_day: days_from_civil(month.year.into(), month.month.into(), 18),
            })
            .collect();
        let months: Vec<(String, i64)> = listed
            .iter()
            .map(|listed| (product.month_id(listed.month), listed.last_trade_day))
            .collect();
        let segments = product.segments(&listed);
        for timeframe in [Timeframe::DAY_1, Timeframe::MINUTE_30] {
            let expected: Vec<(i64, f64)> = segments
                .iter()
                .flat_map(|segment| {
                    let index = listed
                        .iter()
                        .position(|listed| *listed == segment.listed)
                        .expect("listed");
                    let day_of = move |time: i64| {
                        if timeframe == Timeframe::DAY_1 {
                            time.div_euclid(DAY_MS)
                        } else {
                            grid.trading_day_of(time)
                        }
                    };
                    bar_times(grid, timeframe, segment.listed.last_trade_day)
                        .into_iter()
                        .filter(move |(time, _)| {
                            (segment.first_day..=segment.last_day).contains(&day_of(*time))
                        })
                        .map(move |(time, _)| (time, (index + 1) as f64 * 1000.0 + 0.5))
                })
                .collect();
            for round in 0..40 {
                let thin = if dice.below(2) == 0 {
                    usize::MAX
                } else {
                    25 + dice.below(60) as usize
                };
                let limit = 1 + dice.below(150) as usize;
                let rig = Rig::new();
                rig.gateway.list_futures(root, listed.clone());
                serve_months(&rig, grid, &months, thin);
                let venue = venue(&rig);
                let case = format!("{root} {} {round}: {limit}, {thin}", timeframe.label());
                let page = |limit, before| -> Vec<(i64, f64)> {
                    venue
                        .page(&format!("{root}1!"), timeframe, limit, before)
                        .expect("a page")
                        .iter()
                        .map(|candle| (candle.open_time, candle.close))
                        .collect()
                };

                // Back to the start, a page at a time.
                let mut held: Vec<(i64, f64)> = Vec::new();
                let mut before = None;
                loop {
                    let mut older = page(limit, before);
                    assert!(older.len() <= limit, "{case}");
                    let Some(oldest) = older.first() else {
                        break;
                    };
                    before = Some(oldest.0);
                    older.append(&mut held);
                    held = older;
                }
                assert_eq!(held, expected, "{case}");

                // And a page before any moment.
                let at = expected[dice.below(expected.len() as u64) as usize].0;
                let cut = expected.partition_point(|(time, _)| *time < at);
                let tail = &expected[cut.saturating_sub(limit)..cut];
                assert_eq!(page(limit, Some(at)), tail, "{case} before {at}");
            }
        }
    }
}
