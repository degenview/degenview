//! Interactive Brokers' venue against a fake program: the questions it asks and how it reads
//! the answers.

use super::Ibkr;
use crate::error::ErrorKind;
use crate::ports::fakes::{GatewayAsked, Rig};
use crate::ports::gateway::{Bar, Error, OptionMark, Price, Share, Stamp};
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::options::{OptionChains, OptionQuote};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{NAME_SEPARATOR, SymbolSearch};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const MINUTE: i64 = 60_000;
/// 09:30 New York on Friday 2026-11-13, the session's open.
const OPEN: i64 = 1_794_580_200_000;
/// Friday 2026-11-13 as days since 1970.
const FRIDAY: i64 = 20_770;
const DAY_MS: i64 = 86_400_000;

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
            session: SessionMode::Regular,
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
        kind(refused(
            162,
            "Historical Market Data Service error message:No data permissions"
        )),
        ErrorKind::NotInPlan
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
            at_ms: Some(OPEN),
            delayed: false,
            closed: false,
        },
        Price {
            ticker: "BRK B".to_owned(),
            last: 450.0,
            previous_close: None,
            at_ms: Some(OPEN),
            delayed: false,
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
            at_ms: Some(OPEN),
            delayed: false,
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

#[test]
fn extended_hours_fold_on_the_four_am_grid_and_stop_at_eight_pm() {
    let rig = Rig::new();
    let stock = symbol("NVDA").in_session(SessionMode::Extended);
    let first = OPEN - 330 * MINUTE;
    let end = first + 960 * MINUTE;
    for request in [
        CandleRequest::latest(&stock, Timeframe::HOUR_1, 20),
        CandleRequest::between(
            &stock,
            Timeframe::HOUR_1,
            first - 60 * MINUTE,
            end + 60 * MINUTE,
            20,
        ),
    ] {
        rig.gateway
            .answer_bars(minute_bars(first - 30 * MINUTE, 30, 34));
        let candles = venue(&rig).fetch_candles(&request).unwrap();
        assert_eq!(candles.len(), 16);
        for (index, candle) in candles.iter().enumerate() {
            assert_eq!(candle.open_time, first + index as i64 * 60 * MINUTE);
            assert_eq!(candle.volume, 200.0);
        }
    }
    assert!(rig.gateway.asked().iter().all(|ask| matches!(
        ask,
        GatewayAsked::Bars {
            session: SessionMode::Extended,
            ..
        }
    )));
    rig.gateway
        .answer_bars(vec![bar(Stamp::Day(FRIDAY), 100.0)]);
    venue(&rig)
        .fetch_candles(&CandleRequest::latest(&stock, Timeframe::DAY_1, 1))
        .unwrap();
    assert!(matches!(
        rig.gateway.asked().last(),
        Some(GatewayAsked::Bars {
            session: SessionMode::Regular,
            ..
        })
    ));
}

#[test]
fn pre_and_post_prices_share_the_dated_close_until_the_next_open() {
    use degenview_market_core::market::quote::ExtendedSession;
    let rig = Rig::new();
    let ibkr = venue(&rig);
    let fetch = |at_ms| {
        rig.gateway.answer_prices(vec![Price {
            ticker: "AAPL".into(),
            last: 201.0,
            previous_close: Some(123.0),
            at_ms,
            delayed: true,
            closed: true,
        }]);
        ibkr.fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Ibkr, "AAPL")],
        )
        .unwrap()
    };
    let post = Some(OPEN + 400 * MINUTE);
    let pre = Some(Rig::NOON);
    assert!(fetch(None).background.is_none());
    assert!(fetch(Some(OPEN)).background.is_none());
    let overnight = Some(Rig::NOON - 4 * 60 * MINUTE);
    let sunday = Some(Rig::NOON - 10 * 60 * MINUTE);
    assert!(
        fetch(Some(Rig::NOON + MINUTE)).background.is_none(),
        "a future timestamp is not a trade"
    );
    let first = fetch(post);
    assert!(first.outcome.quotes["AAPL"].extended.is_none());
    assert_eq!(
        first.outcome.quotes["AAPL"].feed_delay,
        Some(std::time::Duration::from_secs(900))
    );
    assert!(fetch(pre).background.is_none());
    drop(first);
    // A daily bar that has not caught up with the close cannot be the basis of a move.
    rig.gateway
        .answer_bars(vec![bar(Stamp::Day(FRIDAY - 1), 195.0)]);
    fetch(post).background.unwrap().run();
    let retry = fetch(pre);
    assert!(retry.outcome.quotes["AAPL"].extended.is_none());
    assert!(retry.background.is_none());
    rig.clock.advance(std::time::Duration::from_secs(60));
    rig.gateway.answer_bars(vec![
        bar(Stamp::Day(FRIDAY - 1), 195.0),
        bar(Stamp::Day(FRIDAY), 199.0),
    ]);
    fetch(post).background.unwrap().run();
    for (at, expected) in [
        (post, ExtendedSession::Post),
        (sunday, ExtendedSession::Overnight),
        (overnight, ExtendedSession::Overnight),
        (pre, ExtendedSession::Pre),
    ] {
        let result = fetch(at);
        assert!(result.background.is_none());
        let ext = result.outcome.quotes["AAPL"].extended.unwrap();
        assert_eq!(ext.session, expected);
        assert_eq!(ext.timestamp_ms, at.unwrap());
        assert_eq!(
            (ext.price, ext.regular_close, ext.previous_close),
            (201.0, 199.5, Some(195.5))
        );
    }
    rig.clock.advance(std::time::Duration::from_secs(3 * 3600));
    assert!(fetch(pre).outcome.quotes["AAPL"].extended.is_none());
}

#[test]
fn each_close_has_its_own_job_and_expired_jobs_skip_history() {
    let rig = Rig::new();
    let ibkr = venue(&rig);
    let symbols = ["AAPL", "NVDA", "SPY"];
    let requests = symbols.map(|id| QuoteRequest::plain(DataSource::Ibkr, id));
    let poll = || {
        rig.gateway.answer_prices(
            symbols
                .map(|ticker| Price {
                    ticker: ticker.into(),
                    last: 201.0,
                    previous_close: None,
                    at_ms: Some(Rig::NOON),
                    delayed: false,
                    closed: true,
                })
                .into(),
        );
        ibkr.fetch_quotes(Market::Spot, &requests).unwrap()
    };
    let mut jobs = poll().background.unwrap().into_jobs();
    rig.gateway.fail_bars(Error::TimedOut);
    jobs.next().unwrap()();
    // The failed job backs off, the dropped one is free to retry, the last is pending.
    drop(jobs.next().unwrap());
    let retry = poll().background.unwrap();
    assert_eq!(retry.into_jobs().count(), 1);
    rig.clock.advance(std::time::Duration::from_secs(3 * 3600));
    jobs.next().unwrap()();
    assert!(jobs.next().is_none());
    let history = rig
        .gateway
        .asked()
        .into_iter()
        .filter(|request| matches!(request, GatewayAsked::Bars { .. }))
        .count();
    assert_eq!(history, 1);
}
