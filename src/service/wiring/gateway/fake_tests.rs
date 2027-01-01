//! The real client (`TwsGateway`, on `ibapi`) against the fake Trader Workstation, over a loopback
//! socket: the wire, the connection, pacing, the kept live bars, and how the program's refusals
//! come back. Nothing here says what Interactive Brokers really answers; see `fake_tws.rs`.

use super::bars::Patience;
use super::fake_tws::{CLIENT_ID_IN_USE, FakeTws, NO_SECURITY_DEFINITION, PACING_VIOLATION};
use super::{Connection, TwsGateway};
use degenview_market::ports::gateway::{Bar, BarsRequest, Error, Gateway, Stamp};
use degenview_market_core::Timeframe;
use degenview_market_core::market::option::{self, Right};
use degenview_market_core::market::session::SessionMode;
use std::time::{Duration, Instant};

/// Wednesday 2026-12-16 10:31:30 in New York: an hour into a session, no holiday near.
const MIDSESSION: i64 = 1_797_435_090;
/// The same day, 16:30: the session is over.
const AFTER_CLOSE: i64 = 1_797_456_600;
/// 2026-12-16 as days since 1970.
const DAY: i64 = 20_803;

fn rig() -> (FakeTws, TwsGateway) {
    let fake = FakeTws::start("127.0.0.1:0").expect("a free port");
    fake.set_now(MIDSESSION);
    let gateway = TwsGateway::at(Connection {
        host: "127.0.0.1".to_owned(),
        port: Some(fake.port()),
    });
    (fake, gateway)
}

fn newest(ticker: &str, length: Timeframe, count: usize) -> BarsRequest<'_> {
    BarsRequest {
        ticker,
        length,
        session: SessionMode::Regular,
        before_ms: None,
        count,
    }
}

fn start_ms(bar: &Bar) -> i64 {
    match bar.stamp {
        Stamp::Instant(ms) => ms,
        Stamp::Day(day) => day * 86_400_000,
    }
}

fn assert_ascending(bars: &[Bar]) {
    for pair in bars.windows(2) {
        assert!(
            start_ms(&pair[0]) < start_ms(&pair[1]),
            "{:?} before {:?}",
            pair[0].stamp,
            pair[1].stamp
        );
    }
}

#[test]
fn it_connects_with_the_first_free_client_id_and_says_when_nothing_listens() {
    let (fake, gateway) = rig();
    fake.options().held_ids.extend([4300, 4301]);
    gateway.check().expect("connects past the held ids");
    assert_eq!(fake.client_ids(), [4302]);
    assert_eq!(
        fake.wait_for("market-data-type", 1)
            .iter()
            .map(|request| request.detail.as_str())
            .collect::<Vec<_>>(),
        ["4"],
        "real-time where the account has it, delayed where not"
    );

    let port = fake.port();
    drop(fake);
    let gateway = TwsGateway::at(Connection {
        host: "127.0.0.1".to_owned(),
        port: Some(port),
    });
    match gateway.check() {
        Err(Error::NotRunning(address)) => assert!(address.contains(&port.to_string())),
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_client_id_held_is_not_running_with_the_address() {
    let (fake, gateway) = rig();
    fake.options().held_ids.extend(4300..4310);
    assert!(matches!(gateway.check(), Err(Error::NotRunning(_))));
    // The code of the refusal is the protocol's, so a changed id would be noticed here.
    assert_eq!(CLIENT_ID_IN_USE, 326);
}

#[test]
fn a_search_keeps_usd_shares_with_their_names_and_kinds() {
    let (fake, gateway) = rig();
    let found = gateway.search("AAPL").expect("search");
    let tickers: Vec<_> = found
        .iter()
        .map(|share| (share.ticker.as_str(), share.exchange.as_str()))
        .collect();
    // The Mexican listing and the warrant are left out; the pink sheet is the venue's to judge.
    assert_eq!(tickers, [("AAPL", "NASDAQ"), ("AAPLX", "PINK")]);
    assert_eq!(found[0].name, "APPLE INC");
    assert!(!found[0].fund);

    let found = gateway.search("SPY").expect("search");
    assert_eq!(found.len(), 1);
    assert!(found[0].fund, "stockType ETF");
    // Names are asked for once per share.
    let asked = fake.requests_of("contract").len();
    gateway.search("SPY").expect("search");
    assert_eq!(fake.requests_of("contract").len(), asked);
    // The share class comes back as the program writes it.
    let found = gateway.search("BRK").expect("search");
    assert_eq!(found[0].ticker, "BRK B");
}

#[test]
fn the_newest_bars_come_from_one_live_request_that_keeps_them_current() {
    let (fake, gateway) = rig();
    let bars = gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 40))
        .expect("bars");
    assert_eq!(bars.len(), 40, "the newest count, not the whole fetch");
    assert_ascending(&bars);
    let last = *bars.last().unwrap();
    // 10:30 New York, 5 minute bars from 09:30: the bar of the clock is the newest.
    let Stamp::Instant(opened) = last.stamp else {
        panic!("{last:?}")
    };
    assert_eq!(opened, (MIDSESSION - MIDSESSION % 300) * 1000);
    assert!(last.volume.is_some_and(|volume| volume > 0.0));

    // Asking again is served from the stream: no second history request.
    gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 40))
        .expect("bars");
    assert_eq!(fake.requests_of("historical").len(), 1);

    // The program's clock moves on and the bar it is forming follows.
    fake.set_now(MIDSESSION + 600);
    let deadline = Instant::now() + Duration::from_secs(5);
    let moved = loop {
        let bars = gateway
            .bars(&newest("AAPL", Timeframe::MINUTE_5, 40))
            .expect("bars");
        let now_bar = *bars.last().unwrap();
        if start_ms(&now_bar) > opened || Instant::now() > deadline {
            break (bars, now_bar);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        start_ms(&moved.1) >= (MIDSESSION + 600 - 300) * 1000,
        "{:?}",
        moved.1
    );
    assert_ascending(&moved.0);
    assert_eq!(
        fake.requests_of("historical").len(),
        1,
        "still the same live request"
    );
}

#[test]
fn a_bar_that_ended_while_unwatched_is_not_lost() {
    let (fake, gateway) = rig();
    let first = gateway
        .bars(&newest("MSFT", Timeframe::MINUTE_1, 10))
        .expect("bars");
    let before = *first.last().unwrap();
    // Three minutes pass: the forming bar must end up final, and the new ones present.
    fake.set_now(MIDSESSION + 180);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let bars = gateway
            .bars(&newest("MSFT", Timeframe::MINUTE_1, 10))
            .expect("bars");
        if start_ms(bars.last().unwrap()) >= start_ms(&before) + 180_000
            || Instant::now() > deadline
        {
            assert!(
                start_ms(bars.last().unwrap()) >= start_ms(&before) + 180_000,
                "no update arrived"
            );
            assert_ascending(&bars);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn older_pages_end_where_the_chart_begins_and_fold_to_the_same_numbers() {
    let (fake, gateway) = rig();
    fake.set_now(AFTER_CLOSE);
    // The sessions before the close, as 1 minute and as 5 minute bars.
    let end_ms = AFTER_CLOSE * 1000;
    let page = |length| {
        gateway
            .bars(&BarsRequest {
                ticker: "AAPL",
                length,
                session: SessionMode::Regular,
                before_ms: Some(end_ms),
                count: 390,
            })
            .expect("older page")
    };
    let ones = page(Timeframe::MINUTE_1);
    let fives = page(Timeframe::MINUTE_5);
    assert_ascending(&ones);
    assert!(ones.iter().all(|bar| start_ms(bar) < end_ms));
    // Whatever days come back, five of the 1 minute bars make each 5 minute bar of the same time.
    let mut compared = 0;
    for five in &fives {
        let held: Vec<_> = ones
            .iter()
            .filter(|bar| (start_ms(five)..start_ms(five) + 300_000).contains(&start_ms(bar)))
            .collect();
        if held.len() != 5 {
            continue;
        }
        compared += 1;
        assert_eq!(five.open, held[0].open);
        assert_eq!(five.close, held[4].close);
        assert_eq!(
            five.volume.unwrap(),
            held.iter().map(|bar| bar.volume.unwrap()).sum::<f64>(),
            "volume in shares adds up"
        );
        assert_eq!(
            five.high,
            held.iter().map(|bar| bar.high).fold(f64::MIN, f64::max)
        );
    }
    assert!(compared > 50, "{compared}");
    // History is one plain request each (nothing kept live).
    assert!(
        fake.requests_of("historical")
            .iter()
            .all(|request| request.detail.contains("keep=false"))
    );
}

#[test]
fn days_are_dated_by_their_trading_date_and_the_forming_day_is_last() {
    let (_fake, gateway) = rig();
    let bars = gateway
        .bars(&newest("SPY", Timeframe::DAY_1, 20))
        .expect("days");
    assert!(bars.len() >= 20);
    assert_ascending(&bars);
    let last = bars.last().unwrap();
    assert_eq!(
        last.stamp,
        Stamp::Day(DAY),
        "today's, still forming at 10:30"
    );
    assert!(
        bars.iter()
            .all(|bar| matches!(bar.stamp, Stamp::Day(day) if day % 7 != 2 && day % 7 != 3)),
        "no weekend"
    );
    // Watchlist closes are fetched as a completed history request. Its end
    // marker carries bare trading dates even when minutes use epoch seconds.
    let prior = gateway
        .bars(&BarsRequest {
            before_ms: Some((MIDSESSION - 86400 + 6 * 3600) * 1000),
            ..newest("SPY", Timeframe::DAY_1, 2)
        })
        .unwrap();
    assert_eq!(prior.last().unwrap().stamp, Stamp::Day(DAY - 1));
    // The forming day holds only the trading so far: an hour of the session.
    let full = bars[bars.len() - 2];
    assert!(last.volume.unwrap() < full.volume.unwrap());
}

#[test]
fn prices_are_the_last_trade_and_the_close_before_it() {
    let (fake, gateway) = rig();
    let prices = gateway.prices(&["AAPL", "SPY"]).expect("prices");
    assert_eq!(prices.len(), 2);
    for price in &prices {
        assert!(price.last > 0.0);
        assert!(!price.delayed);
        assert_eq!(price.at_ms, Some(MIDSESSION * 1000));
        let close = price.previous_close.expect("the close before");
        assert_ne!(close, price.last);
    }
    // Each stream is cancelled when its answer is in.
    assert_eq!(fake.requests_of("market-data").len(), 2);
    assert_eq!(fake.wait_for("cancel-market-data", 2).len(), 2);
    // A round starts both quotes before waiting for either to finish.
    let requests = fake.requests();
    let opened = requests
        .iter()
        .take_while(|r| r.kind != "cancel-market-data")
        .filter(|r| r.kind == "market-data")
        .count();
    assert_eq!(opened, 2);
}

#[test]
fn delayed_data_serves_prices_to_an_account_without_a_subscription() {
    let (fake, gateway) = rig();
    fake.options().delayed_only = true;
    let prices = gateway.prices(&["AAPL"]).expect("delayed prices");
    assert_eq!(prices.len(), 1);
    assert!(prices[0].delayed);
    assert_eq!(prices[0].at_ms, Some(MIDSESSION * 1000));
    assert!(prices[0].last > 0.0 && prices[0].previous_close.is_some());
}

#[test]
fn a_share_with_no_data_has_no_price_and_no_error() {
    let (fake, gateway) = rig();
    fake.options().refuse_market_data = true;
    let prices = gateway.prices(&["AAPL"]).expect("not an error");
    assert!(prices.is_empty());
}

#[test]
fn an_unknown_share_is_refused_with_the_programs_code() {
    let (_fake, gateway) = rig();
    match gateway.bars(&newest("NOSUCH", Timeframe::MINUTE_5, 10)) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, NO_SECURITY_DEFINITION),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pacing_violation_comes_back_as_the_programs_refusal() {
    let (fake, gateway) = rig();
    fake.options().pacing_gap = Some(Duration::from_secs(30));
    gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 10))
        .expect("the first");
    match gateway.bars(&newest("MSFT", Timeframe::MINUTE_5, 10)) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, PACING_VIOLATION),
        other => panic!("{other:?}"),
    }
}

#[test]
fn history_requests_are_spaced_apart() {
    let (fake, gateway) = rig();
    for ticker in ["AAPL", "MSFT", "SPY"] {
        gateway
            .bars(&newest(ticker, Timeframe::MINUTE_30, 5))
            .expect("bars");
    }
    let asked = fake.requests_of("historical");
    assert_eq!(asked.len(), 3);
    for pair in asked.windows(2) {
        assert!(
            pair[1].at - pair[0].at >= Duration::from_millis(400),
            "{:?}",
            pair[1].at - pair[0].at
        );
    }
}

#[test]
fn a_lost_connection_is_made_again() {
    let (fake, gateway) = rig();
    gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 10))
        .expect("bars");
    fake.disconnect_all();
    // The client may reconnect itself or the gateway may on the next ask; either way asks answer
    // again within a while and the program has seen a second connection.
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if gateway.search("AAPL").is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "never answered again");
        std::thread::sleep(Duration::from_millis(500));
    }
    assert!(fake.client_ids().len() >= 2, "{:?}", fake.client_ids());
}

#[test]
fn a_connection_closed_by_the_program_after_a_few_requests_fails_cleanly() {
    let (fake, gateway) = rig();
    fake.options().drop_after = Some(3);
    let mut saw_error = false;
    for ticker in ["AAPL", "MSFT", "SPY", "AAPL"] {
        if gateway
            .bars(&newest(ticker, Timeframe::MINUTE_30, 5))
            .is_err()
        {
            saw_error = true;
            break;
        }
    }
    assert!(saw_error);
}

#[test]
fn a_program_that_quit_is_answered_with_an_error_and_not_waited_on() {
    let (fake, gateway) = rig();
    // A chart is open: its newest bars are kept live.
    gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 10))
        .expect("bars");
    fake.stop();
    std::thread::sleep(Duration::from_secs(8));
    for ask in 0..3 {
        let began = Instant::now();
        let answer = gateway.bars(&newest("AAPL", Timeframe::HOUR_1, 10));
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "ask {ask} waited {:?}",
            began.elapsed()
        );
        assert!(answer.is_err(), "ask {ask} answered with the program gone");
    }
}

#[test]
fn a_program_started_again_is_found_again() {
    let (fake, gateway) = rig();
    let port = fake.port();
    gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 10))
        .expect("bars");
    fake.stop();
    drop(fake);
    assert!(gateway.search("AAPL").is_err());
    // It has to be the same port, which the stopped fake, or a child process another test is
    // starting, may hold for a moment yet.
    let deadline = Instant::now() + Duration::from_secs(10);
    let again = loop {
        match FakeTws::start(&format!("127.0.0.1:{port}")) {
            Ok(fake) => break fake,
            Err(error) => assert!(Instant::now() < deadline, "port not free again: {error}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    again.set_now(MIDSESSION);
    // The failure is remembered for a few seconds, so that a busy chart does not knock on a closed
    // door; after that the next ask finds the program.
    let deadline = Instant::now() + Duration::from_secs(15);
    while gateway.search("AAPL").is_err() {
        assert!(Instant::now() < deadline, "never found the program again");
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(again.client_ids().len(), 1);
}

#[test]
fn many_callers_at_once_are_all_answered() {
    let (_fake, gateway) = rig();
    let gateway = std::sync::Arc::new(gateway);
    let began = Instant::now();
    let callers: Vec<_> = (0..6)
        .map(|caller| {
            let gateway = gateway.clone();
            std::thread::spawn(move || {
                for round in 0..3 {
                    let ticker = ["AAPL", "MSFT", "SPY"][(caller + round) % 3];
                    let length = [
                        Timeframe::MINUTE_5,
                        Timeframe::MINUTE_30,
                        Timeframe::MINUTE_15,
                    ][(caller + round) % 3];
                    gateway.bars(&newest(ticker, length, 20)).expect("bars");
                    gateway.search(ticker).expect("search");
                    gateway.prices(&[ticker]).expect("prices");
                }
            })
        })
        .collect();
    for caller in callers {
        caller.join().expect("a caller panicked");
    }
    // Spaced history requests are shared: 6 callers x 3 rounds of one request each, 0.45 s apart.
    assert!(
        began.elapsed() < Duration::from_secs(60),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn a_class_share_is_found_by_the_spelling_the_program_uses() {
    let (_fake, gateway) = rig();
    // The program matches on its own spelling: a dot finds nothing, a space finds the share.
    assert!(gateway.search("BRK.B").expect("search").is_empty());
    let found = gateway.search("BRK B").expect("search");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].ticker, "BRK B");
}

#[test]
fn an_account_with_no_market_data_is_told_so_by_a_chart() {
    let (fake, gateway) = rig();
    fake.options().refuse_market_data = true;
    let error = gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 10))
        .expect_err("no data for this account");
    assert!(
        matches!(&error, Error::Refused { message, .. } if message.contains("permissions")),
        "{error:?}"
    );
}

#[test]
fn an_option_is_listed_marked_and_charted_by_its_occ_symbol() {
    let (fake, gateway) = rig();
    let expiries = gateway.option_expiries("AAPL").expect("dates");
    // 2026-12-18 and 2027-01-15.
    assert_eq!(expiries, [20_805, 20_833]);
    let contracts = gateway
        .option_contracts("AAPL", expiries[0])
        .expect("contracts");
    assert_eq!(contracts.len(), 10);
    let call = contracts
        .iter()
        .find(|symbol| option::parse(symbol).is_some_and(|c| c.right == Right::Call))
        .expect("a call");
    let put = contracts
        .iter()
        .find(|symbol| option::parse(symbol).is_some_and(|c| c.right == Right::Put))
        .expect("a put");

    let marks = gateway.option_marks(&[call, put]).expect("marks");
    let open_interest: Vec<_> = marks.iter().map(|mark| mark.open_interest).collect();
    assert_eq!(
        open_interest,
        [Some(300), Some(200)],
        "each on its own tick"
    );
    assert!(
        marks
            .iter()
            .all(|mark| mark.bid < mark.ask && mark.volume == Some(25))
    );

    let bars = gateway
        .bars(&newest(call, Timeframe::MINUTE_30, 4))
        .expect("bars");
    assert_eq!(bars.len(), 4);
    assert_eq!(fake.requests_of("option-parameters").len(), 1);
}

fn contracts_of(gateway: &TwsGateway) -> Vec<String> {
    gateway.option_contracts("AAPL", 20_805).expect("contracts")
}

#[test]
fn delayed_options_are_marked_though_the_program_says_they_are_delayed() {
    let (fake, gateway) = rig();
    fake.options().delayed_only = true;
    let contracts = contracts_of(&gateway);
    let asked: Vec<&str> = contracts.iter().map(String::as_str).collect();
    let marks = gateway.option_marks(&asked).expect("marks");
    assert_eq!(marks.len(), asked.len());
    assert!(
        marks
            .iter()
            .all(|mark| mark.bid.is_some() && mark.open_interest.is_some())
    );
    // Every stream is given back: the program lets a connection hold some 100.
    fake.wait_for("cancel-market-data", asked.len());
}

#[test]
fn a_contract_with_no_quote_has_no_bid_or_ask() {
    let (fake, gateway) = rig();
    fake.options().untraded_options = true;
    let contracts = contracts_of(&gateway);
    let marks = gateway.option_marks(&[&contracts[0]]).expect("marks");
    assert_eq!(
        (marks[0].bid, marks[0].ask, marks[0].last),
        (None, None, None)
    );
}

#[test]
fn an_account_refused_market_data_still_lists_contracts_without_waiting() {
    let (fake, gateway) = rig();
    fake.options().refuse_market_data = true;
    let contracts = contracts_of(&gateway);
    assert_eq!(contracts.len(), 10);
    let started = Instant::now();
    let marks = gateway.option_marks(&[&contracts[0]]).expect("marks");
    assert!(marks.iter().all(|mark| mark.bid.is_none()));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a refusal ends the wait"
    );
}

/// A gateway that gives up on a kept request after `quiet` of silence, with the market's clock at
/// `now_ms`, against a program that answers history and then says nothing.
fn silent_rig(now_ms: fn() -> i64) -> (FakeTws, TwsGateway) {
    let (fake, mut gateway) = rig();
    fake.options().silent_updates = true;
    gateway.patience = Patience {
        quiet: Duration::from_millis(200),
        now_ms,
    };
    (fake, gateway)
}

fn newest_start(gateway: &TwsGateway) -> i64 {
    let bars = gateway
        .bars(&newest("AAPL", Timeframe::MINUTE_5, 40))
        .expect("bars");
    start_ms(bars.last().expect("a bar"))
}

#[test]
fn a_live_request_that_says_nothing_is_asked_again() {
    let (fake, gateway) = silent_rig(|| MIDSESSION * 1000);
    let first = newest_start(&gateway);
    fake.set_now(MIDSESSION + 600);
    std::thread::sleep(Duration::from_millis(300));

    assert_eq!(newest_start(&gateway), first + 600_000);
    assert_eq!(fake.requests_of("historical").len(), 2);
    // The one replaced is given back: the program limits what a connection streams.
    fake.wait_for("cancel-historical", 1);

    // After the regular close, silence is still a lost feed on an ETH chart.
    let (fake, gateway) = silent_rig(|| AFTER_CLOSE * 1000);
    let request = BarsRequest {
        session: SessionMode::Extended,
        ..newest("AAPL", Timeframe::MINUTE_5, 40)
    };
    gateway.bars(&request).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    gateway.bars(&request).unwrap();
    assert_eq!(fake.requests_of("historical").len(), 2);
}

/// A shut market updates nothing, which is no reason to ask again: after the close, after a half
/// day's early one, and on a holiday.
#[test]
fn a_live_request_is_kept_through_the_quiet_of_a_shut_market() {
    let shut: [fn() -> i64; 3] = [
        || AFTER_CLOSE * 1000,
        // 2026-12-24 13:31:30 in New York.
        || (MIDSESSION + 8 * 86_400 + 3 * 3_600) * 1000,
        // 2026-12-25 10:31:30, a Friday.
        || (MIDSESSION + 9 * 86_400) * 1000,
    ];
    for now_ms in shut {
        let (fake, gateway) = silent_rig(now_ms);
        newest_start(&gateway);
        std::thread::sleep(Duration::from_millis(300));
        newest_start(&gateway);

        assert_eq!(fake.requests_of("historical").len(), 1, "{}", now_ms());
    }
}

#[test]
fn a_silent_request_that_cannot_be_replaced_keeps_its_bars() {
    let (fake, gateway) = silent_rig(|| MIDSESSION * 1000);
    let first = newest_start(&gateway);
    fake.options().pacing_gap = Some(Duration::from_secs(60));
    std::thread::sleep(Duration::from_millis(300));

    assert_eq!(newest_start(&gateway), first);
    // Not tried again until it has been quiet for as long once more.
    assert_eq!(newest_start(&gateway), first);
    assert_eq!(fake.requests_of("historical").len(), 2);
}

#[test]
fn extended_and_regular_bars_keep_separate_streams_and_history() {
    let (fake, gateway) = rig();
    fake.set_now(AFTER_CLOSE + 30);
    let regular = newest("AAPL", Timeframe::MINUTE_5, 200);
    let extended = BarsRequest {
        session: SessionMode::Extended,
        ..regular
    };
    let last = |request: &BarsRequest<'_>| {
        let bars = gateway.bars(request).unwrap();
        let bar = bars.last().unwrap();
        assert!(bar.volume.unwrap() > 0.0);
        start_ms(bar)
    };
    let close = AFTER_CLOSE - 30 * 60;
    assert_eq!(last(&regular), (close - 300) * 1000);
    assert_eq!(last(&extended), AFTER_CLOSE * 1000);
    fake.set_now(AFTER_CLOSE + 330);
    let deadline = Instant::now() + Duration::from_secs(5);
    while last(&extended) == AFTER_CLOSE * 1000 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(last(&extended), (AFTER_CLOSE + 300) * 1000);
    assert_eq!(last(&regular), (close - 300) * 1000);
    assert_eq!(fake.requests_of("historical").len(), 2);
    assert_eq!(
        last(&BarsRequest {
            before_ms: Some(AFTER_CLOSE * 1000),
            ..extended
        }),
        (AFTER_CLOSE - 300) * 1000
    );
}

#[test]
fn overnight_history_joins_early_and_smart_without_leaking_into_extended() {
    let (fake, gateway) = rig();
    let evening = AFTER_CLOSE + 210 * 60; // Wednesday 20:00 New York
    fake.set_now(evening + 30 * 60 + 10);
    let request = |session, count, before_ms| BarsRequest {
        session,
        before_ms,
        ..newest("AAPL", Timeframe::MINUTE_5, count)
    };
    let all = gateway
        .bars(&request(SessionMode::Hours24, 12, None))
        .unwrap();
    assert_eq!(start_ms(all.last().unwrap()), (evening + 1800) * 1000);
    let smart = gateway
        .bars(&request(SessionMode::Hours23, 12, None))
        .unwrap();
    assert_eq!(start_ms(smart.last().unwrap()), (evening - 300) * 1000);
    assert_eq!(fake.requests_of("historical").len(), 2);
    let end = (evening + 7 * 3600) * 1000;
    fake.set_now(end / 1000);
    let history = gateway
        .bars(&request(SessionMode::Hours24, 288, Some(end)))
        .unwrap();
    let night: Vec<_> = history
        .iter()
        .filter(|b| start_ms(b) >= evening * 1000)
        .collect();
    assert_eq!(night.len(), 84);
    for (i, bar) in night.iter().enumerate() {
        assert_eq!(start_ms(bar), (evening + i as i64 * 300) * 1000);
        assert!(bar.volume.unwrap() > 0.0);
    }
    let extended = gateway
        .bars(&request(SessionMode::Extended, 6, Some(end)))
        .unwrap();
    assert_eq!(start_ms(extended.last().unwrap()), (evening - 300) * 1000);
}

#[test]
fn silent_feeds_reconcile_their_last_delayed_bars_once() {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NOW: AtomicI64 = AtomicI64::new(0);
    let regular_close = AFTER_CLOSE - 30 * 60;
    for (session, offset, exchange) in [
        (SessionMode::Regular, 0, "SMART"),
        (SessionMode::Hours24, 4, "SMART"),
        (SessionMode::Hours24, 5, "EARLY"),
    ] {
        let (fake, mut gateway) = silent_rig(|| NOW.load(Ordering::Relaxed));
        gateway.patience.quiet = Duration::ZERO;
        let close = regular_close + offset * 3600;
        let request = BarsRequest {
            session,
            ..newest("AAPL", Timeframe::MINUTE_5, 20)
        };
        let poll = |seconds: i64| {
            NOW.store((close + seconds) * 1000, Ordering::Relaxed);
            fake.set_now(close + seconds - 900);
            gateway.bars(&request).unwrap()
        };
        let calls = || {
            fake.requests_of("historical")
                .iter()
                .filter(|r| r.detail.ends_with(exchange))
                .count()
        };
        let final_bar = |rows: &[Bar]| {
            rows.iter()
                .find(|b| start_ms(b) == (close - 300) * 1000)
                .and_then(|bar| bar.volume)
        };
        assert_eq!(final_bar(&poll(-60)), None);
        let partial = final_bar(&poll(13 * 60)).expect("late partial bar");
        let complete = poll(16 * 60);
        assert!(final_bar(&complete).unwrap() > partial);
        for n in 1..=3 {
            assert!(
                complete
                    .iter()
                    .any(|bar| start_ms(bar) == (close - n * 300) * 1000)
            );
        }
        assert_eq!(calls(), 3);
        poll(17 * 60);
        assert_eq!(calls(), 3, "no more requests to the reconciled feed");
    }
}

#[test]
fn early_no_data_preserves_smart_and_backs_off_until_recovery() {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NOW: AtomicI64 = AtomicI64::new(0);
    let (fake, mut gateway) = rig();
    gateway.patience.now_ms = || NOW.load(Ordering::Relaxed);
    fake.options().no_early_data = true;
    let evening = AFTER_CLOSE + 210 * 60;
    let request = BarsRequest {
        session: SessionMode::Hours24,
        ..newest("AAPL", Timeframe::MINUTE_5, 10)
    };
    let poll = |elapsed: i64| {
        let now = evening + 300 + elapsed;
        NOW.store(now * 1000, Ordering::Relaxed);
        fake.set_now(now);
        let bars = gateway.bars(&request).unwrap();
        start_ms(bars.last().unwrap())
    };
    let early_calls = || {
        fake.requests_of("historical")
            .iter()
            .filter(|r| r.detail.ends_with("EARLY"))
            .count()
    };
    for elapsed in (0..60).step_by(5) {
        assert_eq!(poll(elapsed), (evening - 300) * 1000);
    }
    assert_eq!(early_calls(), 1);
    poll(60);
    assert_eq!(early_calls(), 2);
    fake.options().no_early_data = false;
    poll(175);
    assert_eq!(early_calls(), 2);
    assert!(poll(180) >= evening * 1000);
    assert_eq!(early_calls(), 3);
    poll(185);
    assert_eq!(early_calls(), 3);
}

#[test]
fn an_empty_early_tail_does_not_hide_older_trades() {
    let (fake, gateway) = rig();
    let evening = AFTER_CLOSE + 210 * 60;
    fake.set_now(evening + 310);
    let short = BarsRequest {
        session: SessionMode::Hours24,
        ..newest("AAPL", Timeframe::MINUTE_5, 10)
    };
    fake.options().no_early_data = true;
    gateway.bars(&short).unwrap();
    fake.options().no_early_data = false;
    // Another count asking the same three days should stay backed off.
    gateway.bars(&BarsRequest { count: 12, ..short }).unwrap();
    let early_calls = || {
        fake.requests_of("historical")
            .iter()
            .filter(|r| r.detail.ends_with("EARLY"))
            .count()
    };
    assert_eq!(early_calls(), 1);
    assert_eq!(
        fake.requests_of("historical").len(),
        2,
        "same SMART duration"
    );
    let wider = gateway
        .bars(&BarsRequest {
            count: 500,
            ..short
        })
        .unwrap();
    assert_eq!(early_calls(), 2);
    assert!(
        wider
            .iter()
            .any(|bar| start_ms(bar) == (evening - 86_400) * 1000)
    );
}

#[test]
fn four_around_the_clock_charts_keep_both_feeds_across_refreshes() {
    let (fake, gateway) = rig();
    for _ in 0..2 {
        for symbol in ["AAPL", "MSFT", "SPY", "BRK B"] {
            let bars = gateway
                .bars(&BarsRequest {
                    session: SessionMode::Hours24,
                    ..newest(symbol, Timeframe::MINUTE_5, 10)
                })
                .unwrap();
            assert!(!bars.is_empty());
        }
        assert_eq!(fake.requests_of("historical").len(), 8);
    }
}
