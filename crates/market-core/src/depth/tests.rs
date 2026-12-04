use super::book::MAX_LEVELS;
use super::tape::{PRICES_KEPT, TAPE_ROWS};
use super::*;
use crate::DataSource;
use crate::exchange::{Exchange, ExchangeMarket, Market};
use crate::taker_flow::Taker;

const NOW: i64 = 1_795_000_000_000;

fn price(text: &str) -> Price {
    Price::parse(text).unwrap()
}

fn side(rows: &[(&str, f64)]) -> Vec<(Price, f64)> {
    rows.iter().map(|(p, s)| (price(p), *s)).collect()
}

fn book_of(bids: &[(&str, f64)], asks: &[(&str, f64)]) -> BookEvent {
    BookEvent::Snapshot(Snapshot {
        id: 1,
        levels: Levels {
            bids: side(bids),
            asks: side(asks),
        },
    })
}

fn change(first: u64, bids: &[(&str, f64)], asks: &[(&str, f64)]) -> Event {
    Event::Book(BookEvent::Delta(Delta {
        previous: None,
        first,
        last: first,
        levels: Levels {
            bids: side(bids),
            asks: side(asks),
        },
    }))
}

fn trade(at: &str, size: f64, taker: Taker, time_ms: i64) -> Event {
    Event::Trade(Trade {
        time_ms,
        price: price(at),
        size,
        taker,
    })
}

fn binance() -> DepthRecord {
    DepthRecord::new(Box::new(DiffStream::default()))
}

/// A live record of a Bybit book with a cent tick, bids 99.98 and 99.97, asks 100.01 and 100.03.
fn live() -> DepthRecord {
    let mut record = DepthRecord::new(Box::new(SnapshotAndDeltas::default()));
    record.set_tick(price("0.01"));
    record.link(true);
    record.apply(
        Event::Book(book_of(
            &[("99.98", 4.0), ("99.97", 6.0)],
            &[("100.01", 3.0), ("100.03", 5.0)],
        )),
        NOW,
    );
    record
}

const ROWS: usize = 201;

/// A view that follows the market, with a row size that fits it.
fn following() -> View {
    tall(ROWS)
}

/// A view that follows the market, `rows` rows tall.
fn tall(rows: usize) -> View {
    View {
        group: None,
        centre: None,
        rows,
    }
}

/// Rows of `group` around the market.
fn view(group: &str) -> View {
    View {
        group: Some(price(group)),
        ..following()
    }
}

fn row_at(ladder: &Ladder, text: &str) -> Row {
    *ladder
        .rows
        .iter()
        .find(|row| row.price == price(text))
        .unwrap_or_else(|| panic!("no row at {text}"))
}

#[test]
fn prices_parse_exactly_and_reject_what_is_not_a_decimal() {
    assert_eq!(
        Price::parse("58884.13000000").unwrap().units(),
        58_884_130_000_000_000
    );
    assert_eq!(Price::parse("0.00001234").unwrap().units(), 12_340_000);
    assert_eq!(Price::parse("100").unwrap().units(), 100_000_000_000_000);
    assert_eq!(Price::parse(".5").unwrap().units(), 500_000_000_000);
    assert_eq!(
        Price::parse("1.500000000").unwrap().units(),
        1_500_000_000_000
    );
    // Bitvavo's finest: eleven places.
    assert_eq!(Price::parse("0.00000027689").unwrap().units(), 276_890);
    for bad in [
        "",
        ".",
        "-1",
        "+1",
        "1e5",
        "1,5",
        "abc",
        "1.2.3",
        "1.0000000000001",
        " 1",
        "999999999999999999999999999999999999999",
    ] {
        assert_eq!(Price::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_price_knows_its_places() {
    assert_eq!(price("0.01").decimals(), 2);
    assert_eq!(price("0.00001").decimals(), 5);
    assert_eq!(price("10").decimals(), 0);
    assert_eq!(price("0.5").decimals(), 1);
}

#[test]
fn rounding_goes_to_the_multiples_of_a_step() {
    let step = price("10");
    assert_eq!(price("101").floor_to(step), price("100"));
    assert_eq!(price("101").ceil_to(step), price("110"));
    assert_eq!(price("100").floor_to(step), price("100"));
    assert_eq!(price("100").ceil_to(step), price("100"));
    assert_eq!(price("0.01").floor_to(price("0.05")), Price::ZERO);
}

#[test]
fn a_taker_hits_the_opposite_side_and_a_side_rests_in_the_row_at_or_beyond_its_price() {
    assert_eq!(
        Side::of_taker(Taker::Buy),
        Side::Ask,
        "a buyer lifts the ask"
    );
    assert_eq!(
        Side::of_taker(Taker::Sell),
        Side::Bid,
        "a seller hits the bid"
    );
    let group = price("10");
    assert_eq!(Side::Bid.row_of(price("101"), group), price("100"));
    assert_eq!(Side::Ask.row_of(price("101"), group), price("110"));
    for side in [Side::Bid, Side::Ask] {
        assert_eq!(side.row_of(price("100"), group), price("100"), "on a row");
    }
}

#[test]
fn the_row_sizes_start_at_the_tick_and_the_automatic_one_fits_the_market() {
    let choices = group::choices(price("0.01"));
    assert_eq!(choices[0], price("0.01"));
    assert_eq!(choices[1], price("0.05"));
    assert_eq!(choices.last(), Some(&price("10")));
    assert!(choices.windows(2).all(|pair| pair[0] < pair[1]));
    // Half a percent of 80,000 over 40 rows is 10.
    assert_eq!(group::automatic(price("0.01"), price("80000")), price("10"));
    // A cheap coin gets fine rows, a huge price the largest on offer.
    assert_eq!(
        group::automatic(price("0.0001"), price("1")),
        price("0.0005")
    );
    assert_eq!(
        group::automatic(price("0.0001"), price("1000000000")),
        price("0.1")
    );
}

#[test]
fn bids_fold_down_and_asks_fold_up_so_a_row_is_never_both() {
    let record = live();
    let shown = record.snapshot(view("0.05"), NOW);
    assert_eq!(shown.link, Link::Live);
    let ladder = shown.ladder;
    // 99.98 and 99.97 round down to 99.95; 100.01 and 100.03 round up to 100.05.
    let bids = row_at(&ladder, "99.95");
    assert_eq!((bids.bid, bids.ask), (10.0, 0.0));
    let asks = row_at(&ladder, "100.05");
    assert_eq!((asks.bid, asks.ask), (0.0, 8.0));
    assert_eq!(ladder.scale().size, 10.0);
    assert!(
        ladder
            .rows
            .windows(2)
            .all(|pair| pair[0].price > pair[1].price)
    );
    // The middle of 99.98 and 100.01 is 99.995, in the row of 99.95.
    assert_eq!(ladder.centre(), Some(price("99.95")));
    assert_eq!(ladder.best_bid, Some(price("99.98")));
    assert_eq!(ladder.spread(), Some(price("0.03")));
    let bid_row = ladder.best_bid_row().unwrap();
    assert_eq!(ladder.rows[bid_row].price, price("99.95"));
}

#[test]
fn a_ladder_has_exactly_the_rows_the_view_asks_for_centred_on_the_market() {
    let record = live();
    for rows in [1, 2, 10, 11, ROWS] {
        let view = View {
            group: Some(price("0.05")),
            ..tall(rows)
        };
        let ladder = record.snapshot(view, NOW).ladder;
        assert_eq!(ladder.rows.len(), rows, "{rows} rows");
        // The middle of the market, 99.995, rests in the row of 99.95: row `rows / 2`.
        assert_eq!(ladder.rows[rows / 2].price, price("99.95"), "{rows} rows");
        assert_eq!(ladder.centre(), Some(price("99.95")));
        let step = ladder.group;
        assert!(
            ladder
                .rows
                .windows(2)
                .all(|pair| pair[0].price - pair[1].price == step),
            "a row for every step"
        );
    }
    // A ladder is never without a row, whatever was asked.
    assert_eq!(record.snapshot(tall(0), NOW).ladder.rows.len(), 1);
}

#[test]
fn the_scale_covers_the_rows_built_and_nothing_beyond_them() {
    let mut record = live();
    // A big bid ten ticks of 0.05 below the market.
    record.apply(change(2, &[("99.45", 50.0)], &[]), NOW);
    let near = record
        .snapshot(
            View {
                rows: 5,
                ..view("0.05")
            },
            NOW,
        )
        .ladder;
    assert_eq!(near.scale().size, 10.0, "99.45 is beyond five rows");
    let far = record.snapshot(view("0.05"), NOW).ladder;
    assert_eq!(far.scale().size, 50.0);
}

#[test]
fn a_viewer_can_centre_the_ladder_elsewhere() {
    let record = live();
    let ladder = record
        .snapshot(
            View {
                group: Some(price("0.01")),
                centre: Some(price("100.10")),
                rows: ROWS,
            },
            NOW,
        )
        .ladder;
    assert_eq!(ladder.centre(), Some(price("100.10")));
    assert_eq!(ladder.rows.len(), ROWS);
    assert_eq!(row_at(&ladder, "100.03").ask, 5.0);
}

#[test]
fn a_group_the_market_does_not_offer_is_replaced_by_the_automatic_one() {
    let record = live();
    let shown = record.snapshot(view("3"), NOW);
    assert_eq!(
        shown.ladder.group,
        group::automatic(price("0.01"), price("100"))
    );
    assert_eq!(shown.ladder.group_choices, group::choices(price("0.01")));
}

#[test]
fn the_automatic_row_size_does_not_depend_on_how_many_rows_are_asked_for() {
    let record = live();
    let groups: Vec<Price> = [1, 13, 40, 500]
        .into_iter()
        .map(|rows| record.snapshot(tall(rows), NOW).ladder.group)
        .collect();
    assert!(groups.iter().all(|group| *group == groups[0]), "{groups:?}");
}

#[test]
fn trades_fold_to_where_the_taker_hit_and_show_since_the_first() {
    let mut record = live();
    record.apply(trade("100.01", 2.0, Taker::Buy, NOW + 1_000), NOW + 1_000);
    record.apply(trade("99.98", 1.5, Taker::Sell, NOW + 2_000), NOW + 2_000);
    record.apply(trade("100.02", 0.5, Taker::Buy, NOW + 3_000), NOW + 3_000);
    let shown = record.snapshot(view("0.05"), NOW + 3_000);
    let ladder = &shown.ladder;
    let up = row_at(ladder, "100.05");
    assert_eq!((up.bought, up.sold), (2.5, 0.0));
    let down = row_at(ladder, "99.95");
    assert_eq!((down.bought, down.sold), (0.0, 1.5));
    assert_eq!(ladder.scale().traded, 2.5);
    assert_eq!(shown.tape.since_ms, Some(NOW + 1_000));
    assert_eq!(shown.tape.trades.len(), 3);
    assert_eq!(shown.tape.trades[0].price, price("100.02"), "newest first");
    assert_eq!(shown.tape.last_trade().map(|t| t.taker), Some(Taker::Buy));
}

#[test]
fn the_last_trade_is_in_the_row_where_its_taker_hit() {
    let mut record = live();
    assert_eq!(
        record.snapshot(view("0.05"), NOW).ladder.last_trade_row(),
        None,
        "nothing has traded"
    );
    // A buyer lifts an ask: the row at or above the price.
    record.apply(trade("100.02", 0.5, Taker::Buy, NOW + 1_000), NOW + 1_000);
    let ladder = record.snapshot(view("0.05"), NOW + 1_000).ladder;
    let row = ladder.last_trade_row().unwrap();
    assert_eq!(ladder.rows[row].price, price("100.05"));
    // Out of the rows built, it is in none.
    let few = View {
        rows: 1,
        ..view("0.05")
    };
    let narrow = record.snapshot(few, NOW + 1_000).ladder;
    assert_eq!(narrow.last_trade_row(), None);
    // A seller hits a bid: the row at or below.
    record.apply(trade("99.98", 1.0, Taker::Sell, NOW + 2_000), NOW + 2_000);
    let ladder = record.snapshot(view("0.05"), NOW + 2_000).ladder;
    let row = ladder.last_trade_row().unwrap();
    assert_eq!(ladder.rows[row].price, price("99.95"));
}

#[test]
fn the_tape_keeps_the_latest_trades_and_prunes_far_prices() {
    let mut tape = Tape::default();
    for index in 0..(TAPE_ROWS as i64 + 50) {
        tape.push(Trade {
            time_ms: index,
            price: Price::from_units(100_000_000 + i128::from(index)),
            size: 1.0,
            taker: Taker::Buy,
        });
    }
    assert_eq!(tape.recent().len(), TAPE_ROWS);
    assert_eq!(
        tape.recent().next().map(|t| t.time_ms),
        Some(TAPE_ROWS as i64 + 49)
    );
    assert_eq!(tape.since_ms(), Some(0));
    assert_eq!(
        tape.traded().count(),
        TAPE_ROWS + 50,
        "below the limit, nothing goes"
    );

    for index in 0..(3 * PRICES_KEPT as i64) {
        tape.push(Trade {
            time_ms: index,
            price: Price::from_units(200_000_000 + i128::from(index) * 1_000),
            size: 1.0,
            taker: Taker::Sell,
        });
    }
    let mid = Price::from_units(200_000_000);
    tape.prune(mid);
    assert_eq!(tape.traded().count(), PRICES_KEPT);
    assert!(
        tape.traded().any(|(price, _)| price == mid),
        "the nearest stay"
    );
    let farthest = tape.traded().map(|(price, _)| price).max().unwrap();
    assert!(farthest < Price::from_units(200_000_000 + 3_000 * PRICES_KEPT as i128));
}

#[test]
fn stacked_and_pulled_size_shows_but_size_that_traded_does_not() {
    let mut record = live();
    // 3 more bid at 99.98 (stacked); an offer of 5 at 100.03 withdrawn (pulled).
    record.apply(
        change(2, &[("99.98", 7.0)], &[("100.03", 0.0)]),
        NOW + 1_000,
    );
    let ladder = record.snapshot(view("0.01"), NOW + 1_500).ladder;
    assert_eq!(row_at(&ladder, "99.98").pull_stack, 3.0);
    assert_eq!(row_at(&ladder, "100.03").pull_stack, -5.0);

    // A seller hits 2 of the bid, and the book shows 2 less: not a pull.
    record.apply(trade("99.98", 2.0, Taker::Sell, NOW + 2_000), NOW + 2_000);
    record.apply(change(3, &[("99.98", 5.0)], &[]), NOW + 2_000);
    let ladder = record.snapshot(view("0.01"), NOW + 2_500).ladder;
    assert_eq!(row_at(&ladder, "99.98").pull_stack, 3.0);
}

#[test]
fn what_was_stacked_more_than_ten_seconds_ago_is_forgotten() {
    let mut record = live();
    record.apply(change(2, &[("99.98", 7.0)], &[]), NOW + 1_000);
    let soon = record.snapshot(view("0.01"), NOW + 9_000).ladder;
    assert_eq!(row_at(&soon, "99.98").pull_stack, 3.0);
    let later = record.snapshot(view("0.01"), NOW + 12_000).ladder;
    assert_eq!(row_at(&later, "99.98").pull_stack, 0.0);
}

#[test]
fn a_ladder_says_why_it_is_empty() {
    let mut record = binance();
    assert_eq!(record.snapshot(following(), NOW).link, Link::Connecting);
    record.set_tick(price("0.01"));
    record.link(true);
    // Up, but no snapshot yet.
    let waiting = record.snapshot(following(), NOW);
    assert_eq!(waiting.link, Link::Connecting);
    assert!(waiting.ladder.rows.is_empty());
    assert!(waiting.tape.trades.is_empty());
    assert_eq!(waiting.tick, price("0.01"));

    let mut record = live();
    record.link(false);
    let dropped = record.snapshot(following(), NOW);
    assert_eq!(dropped.link, Link::Reconnecting);
    assert!(dropped.ladder.rows.is_empty(), "the old book is not shown");
    // Back up: the book returns with the next snapshot, not before.
    record.link(true);
    assert_eq!(record.snapshot(following(), NOW).link, Link::Connecting);
    record.apply(Event::Book(book_of(&[("99", 1.0)], &[("101", 1.0)])), NOW);
    assert_eq!(record.snapshot(following(), NOW).link, Link::Live);

    record.mark_unlisted();
    assert_eq!(record.snapshot(following(), NOW).link, Link::Unlisted);
}

#[test]
fn a_gap_in_a_binance_stream_empties_the_ladder_until_a_snapshot() {
    let mut record = binance();
    record.set_tick(price("0.01"));
    record.link(true);
    record.apply(Event::Book(book_of(&[("99", 1.0)], &[("101", 1.0)])), NOW);
    assert_eq!(record.snapshot(following(), NOW).link, Link::Live);
    let skipped = Event::Book(BookEvent::Delta(Delta {
        previous: None,
        first: 50,
        last: 51,
        levels: Levels::default(),
    }));
    assert_eq!(record.apply(skipped, NOW), SyncOutcome::NeedsSnapshot);
    assert_eq!(record.snapshot(following(), NOW).link, Link::Connecting);
}

#[test]
fn a_binance_book_waits_for_its_snapshot_then_places_the_diffs_that_follow_it() {
    let mut record = binance();
    record.set_tick(price("0.01"));
    record.link(true);
    assert!(record.needs_snapshot());
    let early = change(5, &[("99.99", 9.0)], &[]);
    assert_eq!(record.apply(early, NOW), SyncOutcome::NeedsSnapshot);

    let snapshot = Event::Book(book_of(
        &[("99.99", 1.0), ("99.98", 2.0)],
        &[("100.01", 1.5), ("100.03", 1.0)],
    ));
    assert_eq!(record.apply(snapshot, NOW), SyncOutcome::Applied);
    assert!(!record.needs_snapshot());
    // The snapshot is at id 1: a diff that ended there is old, and one that begins at 2 follows.
    let old = Event::Book(BookEvent::Delta(Delta {
        previous: None,
        first: 0,
        last: 1,
        levels: Levels {
            bids: side(&[("99.99", 7.0)]),
            asks: Vec::new(),
        },
    }));
    assert_eq!(record.apply(old, NOW), SyncOutcome::Stale);
    let next = change(2, &[("99.99", 3.0)], &[("100.01", 0.0)]);
    assert_eq!(record.apply(next, NOW), SyncOutcome::Applied);
    let ladder = record.snapshot(view("0.01"), NOW).ladder;
    assert_eq!(row_at(&ladder, "99.99").bid, 3.0);
    assert_eq!(
        ladder.best_ask,
        Some(price("100.03")),
        "the offer was withdrawn"
    );
}

#[test]
fn a_gap_or_a_dropped_link_lets_the_book_and_its_pulls_go() {
    let mut record = binance();
    record.set_tick(price("0.01"));
    record.link(true);
    record.apply(Event::Book(book_of(&[("99", 1.0)], &[("101", 1.0)])), NOW);
    record.apply(change(2, &[("99", 4.0)], &[]), NOW);
    let skipped = change(9, &[("99", 6.0)], &[]);
    assert_eq!(record.apply(skipped, NOW), SyncOutcome::NeedsSnapshot);
    assert!(record.needs_snapshot());
    // The snapshot that follows is not stacked on what was there before.
    record.apply(Event::Book(book_of(&[("99", 1.0)], &[("101", 1.0)])), NOW);
    let ladder = record.snapshot(view("0.01"), NOW).ladder;
    assert_eq!(row_at(&ladder, "99").bid, 1.0);
    assert_eq!(row_at(&ladder, "99").pull_stack, 0.0);

    record.link(false);
    assert!(record.needs_snapshot());
    record.link(true);
    record.apply(Event::Book(book_of(&[("98", 1.0)], &[("102", 1.0)])), NOW);
    let ladder = record.snapshot(view("0.01"), NOW).ladder;
    assert_eq!(
        ladder.best_bid,
        Some(price("98")),
        "nothing of the old book"
    );
}

#[test]
fn a_bybit_book_never_asks_for_a_snapshot() {
    let mut record = live();
    assert!(!record.needs_snapshot());
    record.link(false);
    assert!(!record.needs_snapshot());
}

#[test]
fn a_snapshot_replaces_the_book_and_forgets_what_was_stacked() {
    let mut record = live();
    record.apply(change(2, &[("99.98", 7.0)], &[]), NOW + 1_000);
    record.apply(
        Event::Book(book_of(&[("99.98", 1.0)], &[("100.01", 1.0)])),
        NOW + 2_000,
    );
    let ladder = record.snapshot(view("0.01"), NOW + 2_000).ladder;
    assert_eq!(row_at(&ladder, "99.98").pull_stack, 0.0);
    assert_eq!(row_at(&ladder, "99.97").bid, 0.0, "the old levels are gone");
}

#[test]
fn the_book_reports_the_levels_an_update_changed() {
    let mut book = Book::default();
    let first = Levels {
        bids: side(&[("99", 2.0)]),
        asks: side(&[("101", 1.0)]),
    };
    assert_eq!(book.apply(&first).len(), 2);
    let update = Levels {
        bids: side(&[("99", 5.0), ("98", 1.0), ("97", 0.0)]),
        asks: side(&[("101", 1.0), ("102", 0.0)]),
    };
    let changes = book.apply(&update);
    let at = |side, text| {
        changes
            .iter()
            .find(|c| c.side == side && c.price == price(text))
    };
    assert_eq!(
        at(Side::Bid, "99").map(|c| (c.before, c.after)),
        Some((2.0, 5.0))
    );
    assert_eq!(
        at(Side::Bid, "98").map(|c| (c.before, c.after)),
        Some((0.0, 1.0))
    );
    assert!(
        at(Side::Bid, "97").is_none(),
        "nothing there, nothing removed"
    );
    assert!(at(Side::Ask, "101").is_none(), "the same size is no change");
    assert_eq!(changes.len(), 2);
    let gone = book.apply(&Levels {
        bids: side(&[("99", 0.0)]),
        asks: Vec::new(),
    });
    assert_eq!(gone.len(), 1);
    assert_eq!((gone[0].before, gone[0].after), (5.0, 0.0));
}

#[test]
fn only_what_changes_a_ladder_moves_the_revision() {
    let mut record = live();
    let before = record.revision();
    let stale = change(1, &[("99.98", 1.0)], &[]);
    assert_eq!(record.apply(stale, NOW), SyncOutcome::Stale);
    assert_eq!(record.revision(), before);
    record.apply(change(2, &[("99.98", 1.0)], &[]), NOW);
    assert!(record.revision() > before);
}

#[test]
fn the_book_keeps_the_nearest_levels_and_drops_zero_sizes() {
    let mut book = Book::default();
    let levels = Levels {
        bids: (1..=(MAX_LEVELS as i128 + 10))
            .map(|n| (Price::from_units(n * 1_000_000), 1.0))
            .collect(),
        asks: (1..=(MAX_LEVELS as i128 + 10))
            .map(|n| (Price::from_units((1_000_000 + n) * 1_000_000), 1.0))
            .collect(),
    };
    book.apply(&levels);
    assert_eq!(
        book.best_bid(),
        Some(Price::from_units((MAX_LEVELS as i128 + 10) * 1_000_000))
    );
    assert_eq!(
        book.best_ask(),
        Some(Price::from_units(1_000_001 * 1_000_000))
    );
    let furthest_bid = book
        .bids_between(Price::ZERO, Price::from_units(i128::MAX))
        .next();
    assert_eq!(
        furthest_bid.map(|(p, _)| p),
        Some(Price::from_units(11 * 1_000_000))
    );
    book.apply(&Levels {
        bids: vec![(
            Price::from_units((MAX_LEVELS as i128 + 10) * 1_000_000),
            0.0,
        )],
        asks: Vec::new(),
    });
    assert_eq!(
        book.best_bid(),
        Some(Price::from_units((MAX_LEVELS as i128 + 9) * 1_000_000))
    );
}

#[test]
fn only_spot_markets_of_binance_and_bybit_have_a_book() {
    let btc = market_of(DataSource::Binance, "BTCUSDT").unwrap();
    assert_eq!(
        btc.venue,
        ExchangeMarket::new(Exchange::Binance, Market::Spot)
    );
    assert_eq!(btc.symbol, "BTCUSDT");
    let eth = market_of(DataSource::Bybit, "eth").unwrap();
    assert_eq!(
        (eth.venue, eth.symbol.as_str()),
        (
            ExchangeMarket::new(Exchange::Bybit, Market::Spot),
            "ETHUSDT"
        )
    );
    for source in [
        DataSource::Coinbase,
        DataSource::Kraken,
        DataSource::Alpaca,
        DataSource::CoinGecko,
    ] {
        assert_eq!(market_of(source, "BTCUSDT"), None, "{source:?}");
    }
}
