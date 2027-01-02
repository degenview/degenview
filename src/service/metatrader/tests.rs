use super::*;
use crate::service::cache::disk::DiskCache;
use degenview_market::ports::fakes::{FixedClock, MemoryCache};
use std::cell::RefCell;

const HOUR_S: i64 = 3_600;

/// A terminal the tests fill, and what was asked of it.
#[derive(Default)]
struct Fake {
    running: bool,
    /// Running, but not connected to its broker: it answers from what it holds.
    offline: bool,
    /// The next request for bars is not answered in time.
    busy: bool,
    symbols: Vec<RawSymbol>,
    bars: HashMap<(String, Timeframe), Vec<RawBar>>,
    ticks: HashMap<String, RawTick>,
    connects: usize,
    selected: Vec<String>,
    server: String,
    /// How often the history the clock is told from was read.
    clock_reads: usize,
    /// How often the terminal was asked whether it is connected to its broker.
    online_asked: usize,
    sends: usize,
    account_login: i64,
    positions: Vec<crate::model::metatrader::Position>,
    orders: Vec<crate::model::metatrader::WorkingOrder>,
    lose_protection_reply: bool,
    partial_close: bool,
}

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::default();
    /// The bridge asking, so that every question can check what it holds meanwhile.
    static ASKING: RefCell<std::sync::Weak<Bridge>> = RefCell::default();
}

/// The window reads the state while the terminal is asked, which can take minutes.
fn asked_with_the_state_free() {
    if let Some(bridge) = ASKING.with_borrow(std::sync::Weak::upgrade) {
        assert!(
            bridge.state.try_lock().is_ok(),
            "the state is held while the terminal is asked"
        );
    }
}

fn fake<T>(with: impl FnOnce(&mut Fake) -> T) -> T {
    FAKE.with_borrow_mut(with)
}

struct Wire;

impl Raw for Wire {
    fn positions(&mut self) -> Result<positions::Positions, trading::Failure> {
        Ok(fake(|fake| positions::Positions {
            account: positions::Account {
                server: fake.server.clone(),
                login: fake.account_login,
                mode: 0,
            },
            editable: true,
            positions: fake.positions.clone(),
            currency: crate::model::metatrader::AccountCurrency {
                code: "IDC".into(),
                digits: 2,
            },
            floating: HashMap::new(),
            totals: Default::default(),
            orders: Some(fake.orders.clone()),
        }))
    }

    fn check_pending(
        &mut self,
        change: &pending::Change,
    ) -> Result<pending::Terms, trading::Failure> {
        let book = self.positions()?;
        let orders = book.orders.unwrap();
        if book.account != change.account
            || change
                .action
                .target()
                .is_some_and(|order| !orders.contains(order))
        {
            return Err(trading::Failure::PositionChanged);
        }
        Ok(pending::Terms {
            time: change.action.target().map_or(0, |order| order.time),
        })
    }

    fn send_pending(
        &mut self,
        change: &pending::Change,
        terms: pending::Terms,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<(), trading::Failure> {
        use crate::model::metatrader::{PendingAction, WorkingOrder};
        if self.check_pending(change)? != terms || !still_valid() {
            return Err(trading::Failure::PositionChanged);
        }
        fake(|fake| {
            fake.sends += 1;
            match &change.action {
                PendingAction::Place(draft) => fake.orders.push(WorkingOrder {
                    ticket: 900,
                    draft: draft.clone(),
                    time: terms.time,
                    expiration: 0,
                    state: 1,
                }),
                PendingAction::Amend { order, .. } => {
                    fake.orders
                        .iter_mut()
                        .find(|held| held.ticket == order.ticket)
                        .unwrap()
                        .draft = change.action.requested().into_owned();
                }
                PendingAction::Cancel(order) => {
                    fake.orders.retain(|held| held.ticket != order.ticket)
                }
            }
            if fake.lose_protection_reply {
                Err(trading::Failure::Unknown)
            } else {
                Ok(())
            }
        })
    }

    fn check_position_change(
        &mut self,
        change: &positions::PositionChange,
    ) -> Result<positions::Checked, trading::Failure> {
        use crate::model::metatrader::PositionAction;
        let held = self.positions()?;
        if held.account == change.account && held.positions.contains(&change.position) {
            Ok(match change.action {
                PositionAction::Protection { .. } => positions::Checked::Protection,
                PositionAction::Close => positions::Checked::Close {
                    reference: change.position.entry,
                    execution: 2,
                    filling: 1,
                },
            })
        } else {
            Err(trading::Failure::PositionChanged)
        }
    }

    fn send_position_change(
        &mut self,
        change: &positions::PositionChange,
        _: positions::Checked,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<positions::Execution, trading::Failure> {
        use crate::model::metatrader::PositionAction;
        use positions::Completion;
        self.check_position_change(change)?;
        assert!(still_valid());
        fake(|fake| {
            fake.sends += 1;
            let index = fake
                .positions
                .iter()
                .position(|position| position.ticket == change.position.ticket)
                .unwrap();
            let result = match change.action {
                PositionAction::Protection { kind, price } => {
                    let position = &mut fake.positions[index];
                    (position.sl, position.tp) = position.changed_levels(kind, price);
                    Completion::Protection
                }
                PositionAction::Close if fake.partial_close => {
                    fake.positions[index].lots /= degenview_brokers::Decimal::from(2);
                    Completion::PartialClose
                }
                PositionAction::Close => {
                    fake.positions.remove(index);
                    Completion::Closed
                }
            };
            if fake.lose_protection_reply {
                Err(trading::Failure::Unknown)
            } else {
                Ok(positions::Execution {
                    completion: result,
                    receipt: None,
                })
            }
        })
    }

    fn check_trade(
        &mut self,
        order: &trading::Order,
    ) -> Result<trading::Preview, trading::Failure> {
        Ok(trading::Preview::new(
            order.clone(),
            "Demo broker".into(),
            123,
            true,
            1.2,
            2,
            0,
        ))
    }

    fn send_trade(
        &mut self,
        _: &trading::Preview,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<trading::Receipt, trading::Failure> {
        assert!(still_valid());
        fake(|fake| fake.sends += 1);
        Err(trading::Failure::Unknown)
    }

    fn server(&mut self) -> Result<String, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.server.clone()))
    }

    fn online(&mut self) -> Result<bool, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| {
            fake.online_asked += 1;
            !fake.offline
        }))
    }

    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.symbols.clone()))
    }

    fn select(&mut self, name: &str) -> Result<bool, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| {
            fake.selected.push(name.to_owned());
            fake.symbols.iter().any(|symbol| symbol.name == name)
        }))
    }

    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.ticks.get(name).copied()))
    }

    fn newest(
        &mut self,
        name: &str,
        period: Timeframe,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        if count == CLOCK_BARS {
            fake(|fake| fake.clock_reads += 1);
        }
        self.up_to(name, period, i64::MAX, count)
    }

    fn up_to(
        &mut self,
        name: &str,
        period: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        asked_with_the_state_free();
        if fake(|fake| std::mem::take(&mut fake.busy)) {
            return Err(Fault::Busy);
        }
        Ok(fake(|fake| {
            let held = fake
                .bars
                .get(&(name.to_owned(), period))
                .map_or(&[][..], Vec::as_slice);
            // As a terminal does, a time before the first bar answers that bar.
            let end = held.partition_point(|bar| bar.time <= time).max(1);
            held[end.saturating_sub(count)..end.min(held.len())].to_vec()
        }))
    }
}

fn connect(_path: &str) -> Result<Box<dyn Raw>, Fault> {
    fake(|fake| {
        fake.connects += 1;
        if fake.running {
            Ok(Box::new(Wire) as Box<dyn Raw>)
        } else {
            Err(Fault::NotRunning)
        }
    })
}

fn cache() -> Arc<MemoryCache> {
    Arc::new(MemoryCache::new(Arc::new(FixedClock::at(0))))
}

#[test]
fn metatrader_never_replays_an_uncertain_send_and_requires_acknowledgment() {
    use crate::store::{SharedStore, Store};
    use degenview_brokers::{Decimal, Side};
    use trading::{Failure, Order};

    fake(|fake| fake.running = true);
    let bridge = bridge(
        cache(),
        Settings {
            trading: true,
            ..on()
        },
    );
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let order = Order {
        symbol: "EURUSD.a".into(),
        side: Side::Sell,
        lots: Decimal::new(1, 2),
    };
    assert!(bridge.check().online);
    let account = positions::Account {
        server: "Demo broker".into(),
        login: 123,
        mode: 0,
    };
    let preview = |order, account| {
        let generation = lock(&bridge.state).trading_generation;
        bridge.preview_market_order(order, account, generation, &store)
    };
    let other_account = positions::Account {
        login: 456,
        ..account.clone()
    };
    assert!(matches!(
        preview(order.clone(), &other_account),
        Err(Failure::Expired)
    ));
    let first = preview(order.clone(), &account).unwrap();
    let second = preview(order.clone(), &account).unwrap();
    assert!(matches!(
        bridge.submit_reviewed_market_order(first, &store),
        Err(Failure::Unknown)
    ));
    assert!(bridge.check().online);
    assert!(matches!(
        bridge.submit_reviewed_market_order(second, &store),
        Err(Failure::Expired)
    ));
    let Err(Failure::Pending(pending)) = preview(order.clone(), &account) else {
        panic!("the uncertain send must block a new order");
    };
    assert_eq!(pending.symbol, "EURUSD.a");
    assert!(!pending.buy);
    assert_eq!(fake(|fake| fake.sends), 1);
    bridge.acknowledge_market_order(&store, &pending).unwrap();
    let reviewed = preview(order, &account).unwrap();
    bridge.configure(on());
    assert!(matches!(
        bridge.submit_reviewed_market_order(reviewed, &store),
        Err(Failure::Unavailable)
    ));
    assert_eq!(fake(|fake| fake.sends), 1);
}

#[test]
fn metatrader_position_protection_targets_the_ticket_and_preserves_the_other_level() {
    use crate::model::metatrader::{Position, PositionAction, Protection};
    use crate::store::{SharedStore, Store};
    use degenview_brokers::{Decimal, Side};
    use positions::PositionChange;
    use trading::Failure;

    let position = Position {
        ticket: 11,
        identifier: 11,
        symbol: "EURUSD.a".into(),
        side: Side::Buy,
        lots: Decimal::new(1, 2),
        entry: Decimal::new(120, 2),
        sl: None,
        tp: Some(Decimal::new(125, 2)),
    };
    fake(|fake| {
        fake.running = true;
        fake.account_login = 123;
        let other = Position {
            ticket: 12,
            identifier: 12,
            ..position.clone()
        };
        fake.positions = vec![position.clone(), other];
    });
    let bridge = bridge(
        cache(),
        Settings {
            trading: true,
            ..on()
        },
    );
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    assert!(bridge.check().online);
    bridge.read_chart_positions();
    let (snapshot, true) = bridge.chart_positions().unwrap() else {
        panic!("fresh positions")
    };
    let proposal = |snapshot: &positions::Snapshot, action| PositionChange {
        account: snapshot.book.account.clone(),
        position: snapshot.book.positions[0].clone(),
        action,
    };
    let price = Decimal::new(115, 2);
    let make = || {
        bridge
            .preview_chart_position_change(
                proposal(
                    &snapshot,
                    PositionAction::Protection {
                        kind: Protection::StopLoss,
                        price: Some(price),
                    },
                ),
                snapshot.generation,
                &store,
            )
            .unwrap()
    };
    let old = make();
    bridge.submit_chart_position_change(make(), &store).unwrap();
    let (display, still_current, can_write) = bridge.chart_position_view().unwrap();
    assert!(
        still_current,
        "a successful write should keep the last book visible"
    );
    assert!(!can_write, "wait for the book before applying another edit");
    assert_eq!(
        display.book.positions.as_slice(),
        snapshot.book.positions.as_slice()
    );
    assert!(matches!(
        bridge.submit_chart_position_change(old, &store),
        Err(Failure::PositionChanged)
    ));
    fake(|fake| {
        assert_eq!(fake.positions[0].sl, Some(price));
        assert_eq!(fake.positions[0].tp, position.tp);
        assert_eq!(fake.positions[1].sl, None);
        assert_eq!(fake.sends, 1);
    });
    bridge.read_chart_positions();
    let (snapshot, true) = bridge.chart_positions().unwrap() else {
        panic!("updated positions")
    };
    let next = || {
        proposal(
            &snapshot,
            PositionAction::Protection {
                kind: Protection::TakeProfit,
                price: None,
            },
        )
    };
    let review = bridge
        .preview_chart_position_change(next(), snapshot.generation, &store)
        .unwrap();
    fake(|fake| fake.account_login = 456);
    assert!(matches!(
        bridge.submit_chart_position_change(review, &store),
        Err(Failure::PositionChanged)
    ));
    bridge.read_chart_positions();
    assert_eq!(bridge.chart_positions().unwrap().0.book.account.login, 456);
    fake(|fake| {
        fake.account_login = 123;
        fake.lose_protection_reply = true;
    });
    let review = bridge
        .preview_chart_position_change(next(), snapshot.generation, &store)
        .unwrap();
    assert!(matches!(
        bridge.submit_chart_position_change(review, &store),
        Err(Failure::Unknown)
    ));
    let Err(Failure::Pending(pending)) =
        bridge.preview_chart_position_change(next(), snapshot.generation, &store)
    else {
        panic!("the uncertain edit must block another send")
    };
    let level = pending.protection.unwrap();
    assert_eq!(level.ticket, position.ticket);
    assert!(!level.stop_loss);
    assert!(level.price.is_none());
    assert_eq!(fake(|fake| fake.sends), 2);
    fake(|fake| {
        assert_eq!(fake.positions[0].sl, Some(price));
        assert_eq!(fake.positions[0].tp, None);
        assert_eq!(fake.positions[1].tp, position.tp);
    });
}

#[test]
fn metatrader_close_all_stops_on_changed_account_partial_or_unknown_result() {
    use crate::model::metatrader::Position;
    use crate::store::{SharedStore, Store};
    use degenview_brokers::{Decimal, Side};
    use trading::Failure;

    let first = Position {
        ticket: 21,
        identifier: 21,
        symbol: "EURUSD.a".into(),
        side: Side::Sell,
        lots: Decimal::new(2, 2),
        entry: Decimal::ONE,
        sl: None,
        tp: None,
    };
    let second = Position {
        ticket: 22,
        identifier: 22,
        symbol: "XAUUSD.a".into(),
        ..first.clone()
    };
    for (changed, partial, unknown, expected_sends, expected_closed) in [
        (true, false, false, 0, 0),
        (false, true, false, 1, 0),
        (false, false, true, 1, 0),
        (false, false, false, 2, 2),
    ] {
        fake(|fake| {
            *fake = Fake {
                running: true,
                account_login: 123,
                positions: vec![first.clone(), second.clone()],
                partial_close: partial,
                lose_protection_reply: unknown,
                ..Fake::default()
            };
        });
        let bridge = bridge(
            cache(),
            Settings {
                trading: true,
                ..on()
            },
        );
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        assert!(bridge.check().online);
        bridge.read_chart_positions();
        let (snapshot, true) = bridge.chart_positions().unwrap() else {
            panic!("fresh positions");
        };
        let review = positions::CloseAllReview::new(snapshot);
        if changed {
            fake(|fake| fake.account_login = 456);
        }
        let result = bridge.submit_reviewed_close_all(review, &store);
        assert_eq!(result.total, 2);
        assert_eq!(result.closed, expected_closed);
        assert_eq!(result.partial, partial);
        assert_eq!(fake(|fake| fake.sends), expected_sends);
        if changed {
            assert!(matches!(result.error, Some(Failure::PositionChanged)));
        } else if unknown {
            assert!(matches!(result.error, Some(Failure::Unknown)));
        } else {
            assert!(result.error.is_none());
        }
        let pending = lock(&store).metatrader_pending().unwrap();
        assert_eq!(
            pending.map(|record| record.close_ticket),
            unknown.then_some(Some(first.ticket))
        );
    }
}

#[test]
fn metatrader_close_targets_one_hedged_ticket_and_refreshes_the_partial_fill() {
    use crate::model::metatrader::{Position, PositionAction};
    use crate::store::{SharedStore, Store};
    use degenview_brokers::{Decimal, Side};
    use positions::{Completion, PositionChange};

    let first = Position {
        ticket: 21,
        identifier: 21,
        symbol: "EURUSD.a".into(),
        side: Side::Sell,
        lots: Decimal::new(2, 2),
        entry: Decimal::new(120, 2),
        sl: None,
        tp: None,
    };
    let second = Position {
        ticket: 22,
        identifier: 22,
        ..first.clone()
    };
    fake(|fake| {
        fake.running = true;
        fake.account_login = 123;
        fake.positions = vec![first.clone(), second.clone()];
        fake.partial_close = true;
    });
    let bridge = bridge(
        cache(),
        Settings {
            trading: true,
            ..on()
        },
    );
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    assert!(bridge.check().online);
    bridge.read_chart_positions();
    let prepare = || {
        let (snapshot, true) = bridge.chart_positions().unwrap() else {
            panic!("fresh positions")
        };
        bridge
            .preview_chart_position_change(
                PositionChange {
                    account: snapshot.book.account.clone(),
                    position: snapshot.book.positions[0].clone(),
                    action: PositionAction::Close,
                },
                snapshot.generation,
                &store,
            )
            .unwrap()
    };
    let old = prepare();
    assert_eq!(
        bridge
            .submit_chart_position_change(prepare(), &store)
            .unwrap()
            .completion,
        Completion::PartialClose
    );
    assert!(!bridge.chart_positions().unwrap().1);
    assert!(matches!(
        bridge.submit_chart_position_change(old, &store),
        Err(trading::Failure::PositionChanged)
    ));
    bridge.read_chart_positions();
    let (snapshot, true) = bridge.chart_positions().unwrap() else {
        panic!("updated positions")
    };
    assert_eq!(snapshot.book.positions[0].lots, Decimal::new(1, 2));
    assert_eq!(snapshot.book.positions[1], second);
    fake(|fake| fake.partial_close = false);
    assert_eq!(
        bridge
            .submit_chart_position_change(prepare(), &store)
            .unwrap()
            .completion,
        Completion::Closed
    );
    bridge.read_chart_positions();
    assert_eq!(bridge.chart_positions().unwrap().0.book.positions, [second]);
    assert_eq!(fake(|fake| fake.sends), 2);
}

fn on() -> Settings {
    Settings {
        enabled: true,
        ..Settings::default()
    }
}

#[test]
fn metatrader_pending_refreshes_external_orders_and_reviews_the_exact_ticket() {
    use crate::model::metatrader::{
        PendingAction, PendingAmendment, PendingDraft, PendingKind, Protection, WorkingOrder,
    };
    use crate::store::{SharedStore, Store};
    use degenview_brokers::Decimal;

    running();
    let bridge = bridge(
        cache(),
        Settings {
            trading: true,
            ..on()
        },
    );
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    assert!(bridge.check().online);
    bridge.read_chart_positions();
    assert!(
        bridge
            .chart_positions()
            .unwrap()
            .0
            .book
            .orders
            .as_ref()
            .unwrap()
            .is_empty()
    );
    let phone_order = WorkingOrder {
        ticket: 42,
        draft: PendingDraft {
            symbol: "EURUSD.a".into(),
            kind: PendingKind::BuyLimit,
            lots: Decimal::new(1, 2),
            price: Decimal::new(120, 2),
            sl: Some(Decimal::new(115, 2)),
            tp: Some(Decimal::new(130, 2)),
        },
        time: 2,
        expiration: 1_800_000_000,
        state: 1,
    };
    fake(|fake| fake.orders.push(phone_order.clone()));
    bridge.read_chart_positions();
    let (snapshot, fresh) = bridge.chart_positions().unwrap();
    assert!(fresh);
    assert_eq!(
        snapshot.book.orders.as_deref(),
        Some(std::slice::from_ref(&phone_order))
    );
    let review = |action| {
        bridge
            .preview_chart_pending(
                pending::Change {
                    account: snapshot.book.account.clone(),
                    action,
                },
                snapshot.generation,
                &store,
            )
            .unwrap()
    };
    let price = Decimal::new(121, 2);
    let moving = review(PendingAction::Amend {
        order: phone_order.clone(),
        edit: PendingAmendment::Entry(price),
    });
    let stale_cancel = review(PendingAction::Cancel(phone_order.clone()));
    assert_eq!(fake(|fake| fake.sends), 0);
    bridge.submit_chart_pending(moving, &store).unwrap();
    assert!(!bridge.chart_positions().unwrap().1);
    assert!(matches!(
        bridge.submit_chart_pending(stale_cancel, &store),
        Err(trading::Failure::PositionChanged)
    ));
    bridge.read_chart_positions();
    let mut moved = phone_order.clone();
    moved.draft.price = price;
    assert_eq!(
        bridge.chart_positions().unwrap().0.book.orders.as_deref(),
        Some(std::slice::from_ref(&moved))
    );
    let peer = WorkingOrder {
        ticket: 43,
        ..moved.clone()
    };
    fake(|fake| fake.orders.push(peer.clone()));
    bridge.read_chart_positions();
    let new_sl = Decimal::new(116, 2);
    let amendment = review(PendingAction::Amend {
        order: moved.clone(),
        edit: PendingAmendment::Level(Protection::StopLoss, Some(new_sl)),
    });
    bridge.submit_chart_pending(amendment, &store).unwrap();
    bridge.read_chart_positions();
    moved.draft.sl = Some(new_sl);
    assert!(
        bridge
            .chart_positions()
            .unwrap()
            .0
            .book
            .orders
            .as_ref()
            .is_some_and(|orders| orders.len() == 2
                && orders.contains(&moved)
                && orders.contains(&peer))
    );
    let removal = review(PendingAction::Amend {
        order: moved.clone(),
        edit: PendingAmendment::Level(Protection::TakeProfit, None),
    });
    bridge.submit_chart_pending(removal, &store).unwrap();
    bridge.read_chart_positions();
    moved.draft.tp = None;
    assert!(
        bridge
            .chart_positions()
            .unwrap()
            .0
            .book
            .orders
            .as_ref()
            .is_some_and(|orders| orders.len() == 2
                && orders.contains(&moved)
                && orders.contains(&peer))
    );
    bridge
        .submit_chart_pending(review(PendingAction::Cancel(moved)), &store)
        .unwrap();
    bridge.read_chart_positions();
    let placement = review(PendingAction::Place(phone_order.draft));
    fake(|fake| fake.lose_protection_reply = true);
    assert!(matches!(
        bridge.submit_chart_pending(placement, &store),
        Err(trading::Failure::Unknown)
    ));
    let record = lock(&store).metatrader_pending().unwrap().unwrap();
    assert!(record.pending_entry.is_some());
    assert_eq!(fake(|fake| fake.sends), 5);
}

fn bridge(cache: Arc<MemoryCache>, settings: Settings) -> Arc<Bridge> {
    bridge_on(cache, settings, Box::leak(Box::new(DiskCache::disabled())))
}

fn bridge_on(cache: Arc<MemoryCache>, settings: Settings, disk: &'static DiskCache) -> Arc<Bridge> {
    let bridge = Arc::new(Bridge::new(connect, cache, disk));
    ASKING.set(Arc::downgrade(&bridge));
    bridge.configure(settings);
    bridge
}

fn symbol(name: &str, path: &str) -> RawSymbol {
    RawSymbol {
        name: name.to_owned(),
        path: path.to_owned(),
        base: "EUR".to_owned(),
        currency: "USD".to_owned(),
        digits: 5,
        ..RawSymbol::default()
    }
}

fn utc(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_second()
}

fn bar(time: i64) -> RawBar {
    RawBar {
        time,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        tick_volume: 10,
        real_volume: 0,
    }
}

/// A year of a currency pair's one-hour bars as a terminal on `clock` holds them.
fn year(clock: ServerClock) -> Vec<RawBar> {
    let new_york = degenview_data_core::zone_rules("America/New_York").unwrap();
    (0..52)
        .flat_map(|week| {
            let sunday = utc("2026-01-04T00:00:00Z") + week * 7 * 24 * HOUR_S;
            let offset = new_york.offset_ms((sunday + 21 * HOUR_S) * 1_000) / 1_000;
            let open = sunday + 17 * HOUR_S - offset;
            (0..5 * 24).map(move |hour| bar(clock.to_server(open + hour * HOUR_S)))
        })
        .collect()
}

/// A terminal with a currency pair, whose market is shut: no ticks at all.
fn running() {
    fake(|fake| {
        *fake = Fake {
            running: true,
            symbols: vec![
                symbol("EURUSD.r", "Forex\\Majors\\EURUSD.r"),
                symbol("US500", "Indices\\US500"),
            ],
            ..Fake::default()
        };
        fake.bars.insert(
            ("EURUSD.r".to_owned(), Timeframe::HOUR_1),
            year(ServerClock::EUROPE),
        );
        // Server noon on a summer day: 09:00 UTC on a European clock.
        fake.bars.insert(
            ("US500".to_owned(), Timeframe::HOUR_1),
            vec![
                bar(utc("2026-07-15T12:00:00Z")),
                bar(utc("2026-07-15T13:00:00Z")),
            ],
        );
    });
}

#[test]
fn with_the_market_shut_the_history_tells_the_clock_and_bars_move_to_utc() {
    running();
    let bridge = bridge(cache(), on());
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[0].open_time, utc("2026-07-15T09:00:00Z") * 1_000);
    assert_eq!(bars[0].close_time, bars[1].open_time - 1);
    assert_eq!(bars[0].volume, 10.0);
    let status = bridge.status();
    assert_eq!(status.clock, Some(ServerClock::EUROPE));
    assert!(status.checked && status.connected);
    assert_eq!(status.symbols, 2);
}

#[test]
fn a_chosen_clock_stands() {
    running();
    let bridge = bridge(
        cache(),
        Settings {
            clock: Some(ServerClock::UTC),
            ..on()
        },
    );
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    assert_eq!(bars[0].open_time, utc("2026-07-15T12:00:00Z") * 1_000);
}

#[test]
fn older_bars_end_where_the_history_does() {
    running();
    let bridge = bridge(cache(), on());
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 1).unwrap();
    let older = bridge
        .before("US500", Timeframe::HOUR_1, bars[0].open_time, 100)
        .unwrap();
    assert_eq!(older.len(), 1);
    // The terminal answers its first bar again: that is nothing older.
    let none = bridge
        .before("US500", Timeframe::HOUR_1, older[0].open_time, 100)
        .unwrap();
    assert!(none.is_empty());
}

#[test]
fn nothing_is_read_until_it_is_turned_on() {
    running();
    let bridge = bridge(cache(), Settings::default());
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 1),
        Err(Error::Off)
    );
    assert_eq!(bridge.symbols(), Err(Error::Off));
    assert_eq!(fake(|fake| fake.connects), 0);
}

#[test]
fn what_was_learned_serves_with_the_terminal_closed() {
    running();
    let cache = cache();
    bridge(cache.clone(), on()).check();
    fake(|fake| fake.running = false);
    let next = bridge(cache, on());
    assert_eq!(next.symbols().unwrap().len(), 2);
    assert_eq!(next.status().clock, Some(ServerClock::EUROPE));
    assert_eq!(
        next.newest("US500", Timeframe::HOUR_1, 1),
        Err(Error::Closed)
    );
    assert_eq!(next.status().fault, Some(Fault::NotRunning));
}

#[test]
fn a_symbol_the_broker_does_not_list_is_unknown() {
    running();
    let bridge = bridge(cache(), on());
    assert_eq!(
        bridge.newest("NOPE", Timeframe::HOUR_1, 1),
        Err(Error::UnknownSymbol)
    );
}

#[test]
fn a_symbol_is_put_in_market_watch_once() {
    running();
    let bridge = bridge(cache(), on());
    for _ in 0..3 {
        bridge.newest("US500", Timeframe::HOUR_1, 1).unwrap();
    }
    assert!(bridge.watches("US500"));
    let selected = fake(|fake| fake.selected.clone());
    assert_eq!(selected.iter().filter(|name| *name == "US500").count(), 1);
}

#[test]
fn traded_volume_is_shown_where_there_is_some_and_asked_for() {
    running();
    fake(|fake| {
        let bars = fake
            .bars
            .get_mut(&("US500".to_owned(), Timeframe::HOUR_1))
            .unwrap();
        for bar in bars {
            bar.real_volume = 3;
        }
    });
    let traded = bridge(
        cache(),
        Settings {
            real_volume: true,
            ..on()
        },
    );
    assert_eq!(
        traded.newest("US500", Timeframe::HOUR_1, 1).unwrap()[0].volume,
        3.0
    );
    let changes = bridge(cache(), on());
    assert_eq!(
        changes.newest("US500", Timeframe::HOUR_1, 1).unwrap()[0].volume,
        10.0
    );
}

#[test]
fn stray_traded_counts_in_old_history_do_not_turn_a_currency_pair_over() {
    running();
    // A currency pair whose oldest bars carry a traded count and whose recent ones carry none.
    fake(|fake| {
        let bars = fake
            .bars
            .get_mut(&("EURUSD.r".to_owned(), Timeframe::HOUR_1))
            .unwrap();
        for bar in bars.iter_mut().take(1_000) {
            bar.real_volume = 4;
        }
    });
    let bridge = bridge(
        cache(),
        Settings {
            real_volume: true,
            ..on()
        },
    );
    let newest = bridge.newest("EURUSD.r", Timeframe::HOUR_1, 5_000).unwrap();
    assert!(newest.iter().all(|bar| bar.volume == 10.0));
    // The newest few bars after it settled keep it, and so does an older page of the same symbol.
    let latest = bridge.newest("EURUSD.r", Timeframe::HOUR_1, 2).unwrap();
    assert!(latest.iter().all(|bar| bar.volume == 10.0));
    let older = bridge
        .before(
            "EURUSD.r",
            Timeframe::HOUR_1,
            newest[3_000].open_time,
            1_000,
        )
        .unwrap();
    assert!(older.iter().all(|bar| bar.volume == 10.0));
}

#[test]
fn candles_that_stay_empty_are_a_symbol_without_history() {
    running();
    fake(|fake| {
        fake.bars.remove(&("US500".to_owned(), Timeframe::HOUR_1));
    });
    let bridge = bridge(cache(), on());
    // Just asked: the terminal may be about to hand them over.
    assert!(
        bridge
            .newest("US500", Timeframe::HOUR_1, 10)
            .unwrap()
            .is_empty()
    );
    // Empty for long: the broker has none.
    for since in lock(&bridge.state).empty.values_mut() {
        *since = Instant::now() - NO_HISTORY_AFTER * 2;
    }
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10),
        Err(Error::NoHistory)
    );
    // Once it has candles, the wait starts over.
    fake(|fake| {
        fake.bars.insert(
            ("US500".to_owned(), Timeframe::HOUR_1),
            vec![bar(utc("2026-07-15T12:00:00Z"))],
        );
    });
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        1
    );
    assert!(lock(&bridge.state).empty.is_empty());
}

#[test]
fn a_terminal_that_is_busy_is_waited_for_and_not_asked_again_at_once() {
    fake(|fake| {
        fake.running = true;
        fake.symbols = vec![symbol("EURUSD", "Forex\\EURUSD")];
    });
    let bridge = bridge(cache(), on());
    bridge.symbols().unwrap();
    let connects = fake(|fake| fake.connects);
    fake(|fake| fake.busy = true);
    assert_eq!(
        bridge.newest("EURUSD", Timeframe::WEEK_1, 5_000),
        Err(Error::Busy)
    );
    assert_eq!(fake(|fake| fake.connects), connects);
    assert_eq!(bridge.status().fault, Some(Fault::Busy));
    // The next question goes over a new connection.
    assert!(bridge.newest("EURUSD", Timeframe::WEEK_1, 5_000).is_ok());
    assert_eq!(fake(|fake| fake.connects), connects + 1);
}

#[test]
fn neither_a_search_nor_a_setting_waits_behind_a_question_in_flight() {
    fake(|fake| {
        fake.running = true;
        fake.symbols = vec![symbol("EURUSD", "Forex\\EURUSD")];
    });
    let bridge = bridge(cache(), on());
    bridge.symbols().unwrap();
    let connects = fake(|fake| fake.connects);
    {
        // Held as a question in flight holds it: either call deadlocks here if it waits.
        let _asking = lock(&bridge.wire);
        assert_eq!(bridge.symbols().unwrap().len(), 1);
        bridge.configure(Settings::default());
        bridge.configure(on());
    }
    // The connection the settings could not drop is not asked again.
    bridge.symbols().unwrap();
    assert_eq!(fake(|fake| fake.connects), connects + 1);
}

#[test]
fn a_known_clock_is_not_read_again_until_the_broker_is_another() {
    running();
    fake(|fake| fake.server = "One-Demo".to_owned());
    let kept = cache();
    bridge(kept.clone(), on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 1);
    // The next launch, on the same broker.
    bridge(kept.clone(), on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 1);
    fake(|fake| fake.server = "Two-Demo".to_owned());
    bridge(kept, on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 2);
}

#[test]
fn kept_candles_are_the_brokers_own_and_only_where_asked_for() {
    running();
    fake(|fake| fake.server = "One-Demo".to_owned());
    let folder = std::env::temp_dir().join(format!("degenview-mt5-shelf-{}", std::process::id()));
    let disk: &'static DiskCache = Box::leak(Box::new(DiskCache::at(&folder)));
    let settings = |keep_candles| Settings {
        keep_candles,
        ..on()
    };
    let kept = cache();
    let candles = vec![Kline {
        open_time: 1_000,
        close_time: 1_999,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 10.0,
    }];

    let off = bridge_on(kept.clone(), settings(false), disk);
    off.symbols().unwrap();
    off.keep_candles("EURUSD", Timeframe::HOUR_1, &candles);
    assert_eq!(off.kept_candles("EURUSD", Timeframe::HOUR_1), None);

    let on_one = bridge_on(kept.clone(), settings(true), disk);
    on_one.symbols().unwrap();
    on_one.keep_candles("EURUSD", Timeframe::HOUR_1, &candles);
    // The next launch, with the terminal closed.
    fake(|fake| fake.running = false);
    let later = bridge_on(kept.clone(), settings(true), disk);
    assert_eq!(
        later.kept_candles("EURUSD", Timeframe::HOUR_1),
        Some(candles)
    );
    assert_eq!(later.kept_candles("EURUSD", Timeframe::DAY_1), None);
    // Another broker's prices for the same name are not these.
    fake(|fake| {
        fake.running = true;
        fake.server = "Two-Demo".to_owned();
    });
    let other = bridge_on(kept, settings(true), disk);
    other.symbols().unwrap();
    assert_eq!(other.kept_candles("EURUSD", Timeframe::HOUR_1), None);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_chart_with_no_candles_is_shown_its_newest_few_before_the_rest() {
    running();
    let bridge = bridge(cache(), on());
    let market = VenueSymbol::new(DataSource::MetaTrader, "EURUSD");
    let asked = RefCell::new(Vec::new());
    let open = |bridge: &Bridge, holds_none| {
        let (_, opening) = bridge
            .chart_candles(&market, Timeframe::HOUR_1, 5_000, holds_none, |count| {
                asked.borrow_mut().push(count);
                Ok(LiveCandles::default())
            })
            .unwrap();
        opening
    };
    assert_eq!(open(&bridge, true), Some(Opening::Newest));
    assert_eq!(open(&bridge, false), None);
    bridge.configure(Settings {
        newest_first: false,
        ..on()
    });
    assert_eq!(open(&bridge, true), None);
    assert_eq!(asked.into_inner(), [FIRST_LOOK, 5_000, 5_000]);
}

#[test]
fn a_terminal_cut_off_from_its_broker_is_not_read_as_a_market_that_stopped() {
    running();
    let bridge = bridge(cache(), on());
    let older = || {
        bridge.before(
            "US500",
            Timeframe::HOUR_1,
            utc("2026-07-15T10:00:00Z") * 1_000,
            10,
        )
    };
    bridge.tick("US500").unwrap();
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        2
    );
    fake(|fake| fake.offline = true);
    // Connected a moment ago is taken as still so; the next look after the hold finds it cut off.
    past_the_online_hold(&bridge);
    // What the market does now is not in it; what it held of the past is.
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10),
        Err(Error::Closed)
    );
    assert_eq!(bridge.tick("US500"), Err(Error::Closed));
    assert_eq!(bridge.status().fault, Some(Fault::Offline));
    assert!(!bridge.status().online);
    assert_eq!(older().unwrap().len(), 1);
    // Signed in again: it reads as before, without anything to clear by hand.
    fake(|fake| fake.offline = false);
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        2
    );
    assert_eq!(bridge.status().fault, None);
    assert!(bridge.status().online);
}

/// Moves the last look at the connection back, as if `ONLINE_HOLDS` had passed.
fn past_the_online_hold(bridge: &Bridge) {
    let mut state = lock(&bridge.state);
    state.online_at = state
        .online_at
        .map(|at| at.checked_sub(ONLINE_HOLDS).unwrap_or(at));
}

#[test]
fn a_connection_found_good_is_not_asked_about_again_for_a_few_seconds() {
    running();
    let bridge = bridge(cache(), on());
    bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    let asked = fake(|fake| fake.online_asked);
    for _ in 0..5 {
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
        bridge.tick("US500").unwrap();
    }
    assert_eq!(fake(|fake| fake.online_asked), asked);
    past_the_online_hold(&bridge);
    bridge.tick("US500").unwrap();
    assert_eq!(fake(|fake| fake.online_asked), asked + 1);
    // Cut off, it is asked every time, so that signing in again shows at once.
    fake(|fake| fake.offline = true);
    past_the_online_hold(&bridge);
    assert_eq!(bridge.tick("US500"), Err(Error::Closed));
    fake(|fake| fake.offline = false);
    assert!(bridge.tick("US500").is_ok());
}
