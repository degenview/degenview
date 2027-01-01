//! The live trading panel, its ticket and the Brokers settings page, drawn against the broker
//! crate's mock exchange. A smoke test always runs (every surface draws without panicking and puts
//! something on screen); the pictures are written by hand:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib broker_panel_gallery -- --ignored`.

use crate::service::work_queue::{WorkQueue, wait_until};
use std::cell::Cell;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use degenview_brokers::coinbase::fake::{CoinbaseExchange, credentials, generate_key_pem};
use degenview_brokers::testing::conformance::Exchange as _;
use degenview_brokers::{
    BrokerId, Credentials, MemorySecretStore, OrderDraft, OrderKind, ProductId, SecretStore,
    SecretStoreError, Side, Status, TimeInForce,
};
use eframe::egui::{self, Vec2};

use crate::host::broker::{BrokerHost, account_of, store_journal, test_support};
use crate::store::Store;
use crate::ui::broker::panel::{self, BrokerPanelState, BrokerTab};
use crate::ui::render_tests::Screen;
use crate::ui::{settings::brokers, theme};

const ID: BrokerId = BrokerId::new("coinbase");

/// The worker [`on_the_screen`] draws on: one of its own, so that a frame's jobs never wait behind
/// the frames.
static SCREEN: WorkQueue = WorkQueue::new(2);

thread_local! {
    /// Set on the worker that draws.
    static DRAWS_THE_SCREEN: Cell<bool> = const { Cell::new(false) };
}

/// The secrets of a [`rig`]. Any call may sit on a Keychain prompt for as long as the user takes,
/// so one from the thread that draws the screen fails the test.
#[derive(Default)]
struct OffScreenSecrets(MemorySecretStore);

impl OffScreenSecrets {
    fn keychain(&self) -> &MemorySecretStore {
        assert!(
            !DRAWS_THE_SCREEN.get(),
            "the screen waited for the secret store"
        );
        &self.0
    }
}

impl SecretStore for OffScreenSecrets {
    fn load(
        &self,
        broker: BrokerId,
        profile: &str,
    ) -> Result<Option<Credentials>, SecretStoreError> {
        self.keychain().load(broker, profile)
    }
    fn save(
        &self,
        broker: BrokerId,
        profile: &str,
        credentials: &Credentials,
    ) -> Result<(), SecretStoreError> {
        self.keychain().save(broker, profile, credentials)
    }
    fn delete(&self, broker: BrokerId, profile: &str) -> Result<(), SecretStoreError> {
        self.keychain().delete(broker, profile)
    }
    fn is_configured(&self, broker: BrokerId, profile: &str) -> bool {
        self.keychain().is_configured(broker, profile)
    }
}

struct Rig {
    exchange: CoinbaseExchange,
    store: Arc<Mutex<Store>>,
    host: Arc<BrokerHost>,
    hub: Arc<crate::host::trading::TradingHub>,
}

fn rig() -> Rig {
    let exchange = CoinbaseExchange::start();
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let env = test_support::env(&exchange);
    let host = BrokerHost::new(
        Arc::new(OffScreenSecrets::default()),
        Arc::new(store_journal(store.clone())),
        Some(store.clone()),
        env,
        test_support::runtime,
    );
    let paper = Arc::new(Mutex::new(crate::host::paper::PaperHost::load(
        store.clone(),
    )));
    let hub = crate::host::trading::TradingHub::new(host.clone(), paper, Some(store.clone()));
    Rig {
        exchange,
        store,
        host,
        hub,
    }
}

#[track_caller]
fn wait(what: &str, ready: impl FnMut() -> bool) {
    wait_until(&format!("timed out waiting for {what}"), ready);
}

fn limit(side: Side, size: &str, price: &str) -> OrderDraft {
    OrderDraft {
        product: ProductId::new("BTC-USD"),
        side,
        kind: OrderKind::Limit {
            base_size: size.parse().unwrap(),
            price: price.parse().unwrap(),
            tif: TimeInForce::GoodTilCancelled,
            post_only: false,
        },
        approved: Default::default(),
        reduce_only: false,
    }
}

/// A connected account holding a resting buy, a resting sell and a partly filled order.
fn live_rig() -> Rig {
    let rig = rig();
    rig.host
        .adopt(ID, credentials(&generate_key_pem()))
        .wait()
        .unwrap();
    wait("live", || {
        rig.host
            .snapshot(ID)
            .is_some_and(|s| s.status == Status::Live)
    });
    let runtime = rig.host.runtime(ID).unwrap();
    runtime
        .submit(limit(Side::Buy, "0.002", "89000.00"), account_of(&runtime))
        .wait()
        .unwrap();
    runtime
        .submit(
            limit(Side::Sell, "0.0015", "93000.00"),
            account_of(&runtime),
        )
        .wait()
        .unwrap();
    let third = runtime
        .submit(limit(Side::Buy, "0.001", "88000.00"), account_of(&runtime))
        .wait()
        .unwrap();
    rig.exchange
        .change_order(third.order_id.as_str(), "OPEN", "0.0004", true);
    wait("three orders and a fill", || {
        let snapshot = rig.host.snapshot(ID).unwrap();
        snapshot.working_orders().count() == 3 && !snapshot.fills.is_empty()
    });
    rig
}

fn frames(
    screen: &mut Screen,
    count: usize,
    mut body: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..count {
        last = Some(screen.run(
            vec![egui::Event::PointerMoved(egui::pos2(600.0, 40.0))],
            |ui| {
                theme::sync(ui.ctx());
                body(ui);
            },
        ));
        std::thread::sleep(Duration::from_millis(15));
    }
    last.unwrap()
}

fn shapes(output: &egui::FullOutput) -> usize {
    output.shapes.len()
}

/// The broker's commands, as the workspace hands them to the panel.
fn commands(host: &Arc<BrokerHost>) -> crate::trading::broker::backend::BrokerBackend {
    let broker = degenview_brokers::registry::by_id(ID).expect("coinbase");
    crate::trading::broker::backend::BrokerBackend::new(host.clone(), broker)
}

/// The panel as the workspace draws it: the shared header's venue and the account strip.
fn draw(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    host: &Arc<BrokerHost>,
) -> Vec<crate::ui::trade::panel_header::PanelEvent> {
    use crate::trading::backend::TradingBackend;
    let broker = degenview_brokers::registry::by_id(ID).expect("coinbase");
    let backend = crate::trading::broker::backend::BrokerBackend::new(host.clone(), broker);
    let stats = backend.stats();
    let bar = crate::ui::trade::panel_header::sample_bar(
        crate::model::broker::venue::TradingVenue::Broker(ID),
        crate::trading::model::VenueKind::Live,
        "Coinbase",
    );
    let context = panel::PanelContext {
        confirm_single_cancel: host.prefs(ID).confirm_single_cancel,
    };
    panel::ui(ui, state, &backend, context, &bar, stats.as_ref())
}

fn show_panel(
    screen: &mut Screen,
    state: &mut BrokerPanelState,
    host: &Arc<BrokerHost>,
    height: f32,
) -> egui::FullOutput {
    frames(screen, 3, |ui| {
        egui::Panel::bottom(egui::Id::unique("broker-gallery"))
            .exact_size(height)
            .frame(egui::Frame::new().fill(crate::ui::kit::window()))
            .show(ui, |ui| {
                draw(ui, state, host);
            });
    })
}

#[test]
fn every_live_trading_surface_draws() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let mut screen = Screen::new(Vec2::new(1_100.0, 420.0));

    let mut state = BrokerPanelState::default();
    assert!(
        shapes(&show_panel(&mut screen, &mut state, &rig.host, 380.0)) > 40,
        "the orders tab"
    );
    for tab in [BrokerTab::History, BrokerTab::Fills, BrokerTab::Balances] {
        state.set_tab(tab);
        let output = show_panel(&mut screen, &mut state, &rig.host, 380.0);
        assert!(shapes(&output) > 20, "{tab:?}");
    }

    // The Brokers settings page, with a connected card.
    let mut page_state = brokers::BrokersState::default();
    let mut page = Screen::new(Vec2::new(600.0, 900.0));
    let output = frames(&mut page, 3, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            brokers::body(ui, &mut page_state, &rig.hub);
        });
    });
    assert!(shapes(&output) > 20, "the settings page");

    // And a broker that is not connected.
    let idle = self::rig();
    let output = frames(&mut page, 3, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            brokers::body(ui, &mut brokers::BrokersState::default(), &idle.hub);
        });
    });
    assert!(shapes(&output) > 20, "the page before connecting");

    // The panel for a broker that is not connected says how to connect.
    let mut state = BrokerPanelState::default();
    let output = show_panel(&mut screen, &mut state, &idle.host, 380.0);
    assert!(shapes(&output) > 5);
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .collect()
}

#[test]
fn cancelling_asks_first_for_many_and_a_requested_cancel_leaves_the_order_listed() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let snapshot = rig.host.snapshot(ID).unwrap();
    let ids: Vec<_> = snapshot
        .working_orders()
        .map(|v| v.order.id.clone())
        .collect();
    assert_eq!(ids.len(), 3);
    let cancels = |rig: &Rig| {
        rig.exchange.rest.with_state(|s| {
            s.requests_seen
                .iter()
                .filter(|r| r.contains("batch_cancel"))
                .count()
        })
    };

    let mut state = BrokerPanelState::default();
    // Two orders: always asks, and nothing is sent until the user says so.
    let backend = commands(&rig.host);
    state.request_cancel_for_test(
        Some(&backend),
        ids[..2].iter().map(|id| id.as_str().to_owned()).collect(),
        false,
    );
    assert!(state.cancel_ask_open());
    assert_eq!(cancels(&rig), 0);
    // One order with the question turned off: sent at once, and the order stays until the broker says.
    let mut single = BrokerPanelState::default();
    single.request_cancel_for_test(Some(&backend), vec![ids[2].as_str().to_owned()], false);
    assert!(!single.cancel_ask_open());
    wait("the cancel to reach the exchange", || cancels(&rig) == 1);
    wait("the broker's answer", || {
        rig.host.snapshot(ID).unwrap().orders.iter().any(|v| {
            v.order.id == ids[2] && v.order.status == degenview_brokers::OrderStatus::CancelQueued
        })
    });
    let listed = rig.host.snapshot(ID).unwrap();
    assert!(
        listed.orders.iter().any(|v| v.order.id == ids[2]),
        "still listed until the broker confirms"
    );
    assert_eq!(
        listed.working_orders().count(),
        3,
        "all three are still working orders"
    );
}

#[test]
fn an_edit_is_previewed_confirmed_and_sent_as_an_edit_never_a_cancel_and_replace() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let snapshot = rig.host.snapshot(ID).unwrap();
    let order = snapshot
        .working_orders()
        .find(|v| v.order.side == Side::Sell)
        .map(|v| v.order.clone())
        .unwrap();
    let mut state = BrokerPanelState::default();
    assert!(state.begin_edit(
        Some(&commands(&rig.host)),
        order.id.as_str(),
        Some("92500.00".parse().unwrap())
    ));
    let mut screen = Screen::new(Vec2::new(900.0, 700.0));
    let mut run = |events: Vec<egui::Event>, state: &mut BrokerPanelState| {
        screen.run(events, |ui| {
            theme::sync(ui.ctx());
            egui::Panel::bottom(egui::Id::unique("edit-gallery"))
                .exact_size(300.0)
                .show(ui, |ui| {
                    draw(ui, state, &rig.host);
                });
        })
    };
    wait_until("the broker's preview of the edit should arrive", || {
        let there = state.edit_ready();
        if !there {
            run(vec![], &mut state);
        }
        there
    });
    state.press_edit_review();
    run(vec![], &mut state);
    run(vec![], &mut state);
    assert!(state.edit_confirming(), "the change is shown for approval");
    let sent = |rig: &Rig| {
        rig.exchange.rest.with_state(|s| {
            s.requests_seen
                .iter()
                .filter(|r| r.ends_with("/orders/edit"))
                .count()
        })
    };
    assert_eq!(sent(&rig), 0, "nothing is changed before approval");
    // Open for long enough to be read.
    for _ in 0..6 {
        run(vec![], &mut state);
    }
    for events in [key(egui::Key::Tab), key(egui::Key::Tab)] {
        run(events, &mut state);
    }
    run(key(egui::Key::Enter), &mut state);
    wait("the edit to reach the exchange", || sent(&rig) == 1);
    wait("the sheet to close", || {
        run(vec![], &mut state);
        !state.edit_open()
    });
    let seen = rig.exchange.rest.with_state(|s| s.requests_seen.clone());
    assert!(
        !seen.iter().any(|r| r.contains("batch_cancel")),
        "an edit never cancels"
    );
    assert_eq!(
        seen.iter()
            .filter(|r| r.as_str() == "POST /api/v3/brokerage/orders")
            .count(),
        3,
        "and never places a new order"
    );
    let body = rig
        .exchange
        .rest
        .server
        .requests()
        .into_iter()
        .find(|r| r.path().ends_with("/orders/edit"))
        .unwrap()
        .body;
    assert!(body.contains("\"price\":\"92500.00\""), "{body}");
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_live_trading() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    for light in [false, true] {
        let suffix = if light { "light" } else { "dark" };
        let theme_pref = if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        };

        let mut screen = Screen::new(Vec2::new(1_100.0, 400.0));
        screen.ctx.set_theme(theme_pref);
        let mut state = BrokerPanelState::default();
        let output = show_panel(&mut screen, &mut state, &rig.host, 380.0);
        screen.save(&format!("live-panel-orders-{suffix}"), output);
        for (name, tab) in [
            ("history", BrokerTab::History),
            ("fills", BrokerTab::Fills),
            ("balances", BrokerTab::Balances),
        ] {
            state.set_tab(tab);
            std::thread::sleep(Duration::from_millis(200));
            let output = show_panel(&mut screen, &mut state, &rig.host, 380.0);
            let output = if tab == BrokerTab::History {
                std::thread::sleep(Duration::from_millis(300));
                show_panel(&mut screen, &mut state, &rig.host, 380.0)
            } else {
                output
            };
            screen.save(&format!("live-panel-{name}-{suffix}"), output);
        }

        let idle = self::rig();
        for (name, width, height, connected, open) in [
            ("connected", 620.0, 980.0, true, true),
            ("idle", 620.0, 980.0, false, true),
            ("folded", 620.0, 300.0, true, false),
            ("narrow", 300.0, 1500.0, true, true),
            ("narrow-idle", 300.0, 1500.0, false, true),
        ] {
            let hub = if connected {
                rig.hub.clone()
            } else {
                idle.hub.clone()
            };
            let mut page_state = brokers::BrokersState::default();
            if open {
                page_state.open_for_test("coinbase");
                page_state.open_for_test("coinbase-sandbox");
                page_state.open_for_test("binance");
            }
            let mut page = Screen::new(Vec2::new(width, height));
            page.ctx.set_theme(theme_pref);
            // The logos are images: they decode on a loader's thread, over a few frames.
            egui_extras::install_image_loaders(&page.ctx);
            let mut draw = |page: &mut Screen| {
                frames(page, 3, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        brokers::body(ui, &mut page_state, &hub);
                    });
                })
            };
            draw(&mut page);
            std::thread::sleep(Duration::from_millis(400));
            let output = draw(&mut page);
            page.save(&format!("live-settings-{name}-{suffix}"), output);
        }
    }

    // The record of unconfirmed orders cannot be read: the panel says so and orders are paused.
    let broken = live_rig();
    broken.host.corrupt_pending_record_for_test();
    wait("the unreadable record to be noticed", || {
        broken
            .host
            .snapshot(ID)
            .is_some_and(|s| s.journal_error.is_some())
    });
    let mut screen = Screen::new(Vec2::new(1_100.0, 400.0));
    let mut state = BrokerPanelState::default();
    let output = show_panel(&mut screen, &mut state, &broken.host, 380.0);
    screen.save("live-panel-journal-unreadable-dark", output);
}

fn posts(rig: &Rig, suffix: &str) -> usize {
    rig.exchange.rest.with_state(|s| {
        s.requests_seen
            .iter()
            .filter(|r| r.starts_with("POST") && r.ends_with(suffix))
            .count()
    })
}

#[test]
fn an_edit_cannot_be_reviewed_before_or_without_the_brokers_preview() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let snapshot = rig.host.snapshot(ID).unwrap();
    let order = snapshot
        .working_orders()
        .find(|v| v.order.side == Side::Sell)
        .map(|v| v.order.clone())
        .unwrap();
    rig.exchange.rest.with_state(|s| s.fail_preview = true);
    let mut state = BrokerPanelState::default();
    assert!(state.begin_edit(
        Some(&commands(&rig.host)),
        order.id.as_str(),
        Some("92500.00".parse().unwrap())
    ));
    let mut screen = Screen::new(Vec2::new(900.0, 700.0));
    let mut run = |events: Vec<egui::Event>, state: &mut BrokerPanelState| {
        screen.run(events, |ui| {
            theme::sync(ui.ctx());
            egui::Panel::bottom(egui::Id::unique("edit-gate"))
                .exact_size(300.0)
                .show(ui, |ui| {
                    draw(ui, state, &rig.host);
                });
        })
    };
    // Before any answer exists (the preview is asked for after typing pauses): not reviewable.
    run(vec![], &mut state);
    assert!(
        !state.edit_review_enabled(),
        "the Review button is off before the preview"
    );
    state.press_edit_review();
    run(vec![], &mut state);
    assert!(!state.edit_confirming(), "no review before the preview");

    // The preview fails: still not reviewable, and the edit is never sent.
    wait_until("the preview should fail", || {
        let there = state.edit_preview_failed();
        if !there {
            run(vec![], &mut state);
        }
        there
    });
    assert!(
        !state.edit_review_enabled(),
        "the Review button is off when the broker could not preview"
    );
    state.press_edit_review();
    run(vec![], &mut state);
    run(vec![], &mut state);
    assert!(
        !state.edit_confirming(),
        "no review without the broker's answer"
    );
    assert_eq!(posts(&rig, "/orders/edit"), 0, "nothing was sent");

    // Once the broker can preview and is asked again, the review opens.
    rig.exchange.rest.with_state(|s| s.fail_preview = false);
    state.retry_edit_preview();
    wait_until("the second preview should arrive", || {
        let there = state.edit_ready();
        if !there {
            run(vec![], &mut state);
        }
        there
    });
    run(vec![], &mut state);
    assert!(state.edit_review_enabled(), "and on again once it did");
    state.press_edit_review();
    run(vec![], &mut state);
    run(vec![], &mut state);
    assert!(state.edit_confirming());
    assert_eq!(posts(&rig, "/orders/edit"), 0, "approval is still to come");
}

/// The change the user approved was worked out for the order as it was. A partial fill that lands
/// while the dialog is open means those figures describe another order: the review is dropped,
/// nothing is sent, and the sheet shows the order as it is now.
#[test]
fn a_review_of_an_edit_does_not_survive_the_order_changing_under_it() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let snapshot = rig.host.snapshot(ID).unwrap();
    let order = snapshot
        .working_orders()
        .find(|v| v.order.side == Side::Sell)
        .map(|v| v.order.clone())
        .unwrap();
    let mut state = BrokerPanelState::default();
    assert!(state.begin_edit(
        Some(&commands(&rig.host)),
        order.id.as_str(),
        Some("92500.00".parse().unwrap())
    ));
    let mut screen = Screen::new(Vec2::new(900.0, 700.0));
    let mut run = |events: Vec<egui::Event>, state: &mut BrokerPanelState| {
        screen.run(events, |ui| {
            theme::sync(ui.ctx());
            egui::Panel::bottom(egui::Id::unique("edit-changes"))
                .exact_size(300.0)
                .show(ui, |ui| {
                    draw(ui, state, &rig.host);
                });
        })
    };
    wait_until("the preview should arrive", || {
        let there = state.edit_ready();
        if !there {
            run(vec![], &mut state);
        }
        there
    });
    state.press_edit_review();
    run(vec![], &mut state);
    run(vec![], &mut state);
    assert!(state.edit_confirming(), "the change is shown for approval");
    assert_eq!(
        state.edit_filled_size(),
        Some(degenview_brokers::Decimal::ZERO)
    );

    // A partial fill arrives while the dialog is open.
    rig.exchange
        .change_order(order.id.as_str(), "OPEN", "0.0004", true);
    wait("the review to be dropped", || {
        run(vec![], &mut state);
        !state.edit_confirming()
    });
    assert!(state.edit_open(), "the sheet stays, for a new review");
    assert_eq!(
        state.edit_filled_size(),
        Some("0.0004".parse().unwrap()),
        "it shows the order as it is now"
    );
    assert!(
        state
            .edit_error_text()
            .is_some_and(|text| text.contains("order changed")),
        "{:?}",
        state.edit_error_text()
    );
    assert_eq!(posts(&rig, "/orders/edit"), 0, "nothing was sent");
}

/// Runs `draws` as the screen and fails, instead of hanging, when it never comes back: what a
/// frame does that waits for a lock its own window holds.
fn on_the_screen(draws: impl FnOnce() + Send + 'static) {
    let screen = SCREEN.start(None, move || {
        DRAWS_THE_SCREEN.set(true);
        draws();
    });
    assert!(screen.wait().is_some(), "a frame panicked, see above");
}

/// One frame of the Brokers settings page, drawn as the Settings window draws it: with the shared
/// store locked. The pause after it, unlocked, is when the workers get at the store.
fn settings_frame(
    screen: &mut Screen,
    rig: &Rig,
    state: &mut brokers::BrokersState,
    events: Vec<egui::Event>,
) {
    let held = rig.store.lock().expect("the store");
    screen.run(events, |ui| {
        theme::sync(ui.ctx());
        egui::CentralPanel::default().show(ui, |ui| {
            brokers::body(ui, state, &rig.hub);
        });
    });
    drop(held);
    std::thread::sleep(Duration::from_millis(5));
}

/// Typing a key and pressing Connect must never stall a frame. What can stall one is waiting on the
/// interface thread for the secret store or for the store the window holds (that froze the app), so
/// both are out of reach here; the check, the save and the connection happen elsewhere.
#[test]
fn connecting_a_key_from_the_settings_page_never_stalls_a_frame() {
    let rig = rig();
    on_the_screen(move || {
        let broker = degenview_brokers::registry::by_id(ID).expect("coinbase");
        let key = credentials(&generate_key_pem());
        let mut state = brokers::BrokersState::default();
        let mut screen = Screen::new(Vec2::new(600.0, 900.0));
        settings_frame(&mut screen, &rig, &mut state, vec![]);
        state.connect_for_test(
            &rig.host,
            broker,
            &[
                ("name", key.get("name").unwrap()),
                ("private_key", key.get("private_key").unwrap()),
            ],
        );
        wait_until("the key never connected", || {
            settings_frame(&mut screen, &rig, &mut state, vec![]);
            rig.host
                .snapshot(ID)
                .is_some_and(|s| s.status == Status::Live)
        });
        for _ in 0..20 {
            settings_frame(&mut screen, &rig, &mut state, vec![]);
        }
        assert!(rig.host.snapshot(ID).is_some(), "connected");
    });
}

/// A base64 secret (Coinbase's Ed25519 form) typed or pasted into the secret box, character by
/// character and at once: every character arrives and no frame waits on anything.
#[test]
fn typing_a_base64_secret_never_stalls_a_frame() {
    let rig = rig();
    on_the_screen(move || {
        let broker = degenview_brokers::registry::by_id(ID).expect("coinbase");
        let credential = &broker.descriptor().credential_fields[1];
        let secret = "M".repeat(86) + "==";
        let mut screen = Screen::new(Vec2::new(600.0, 900.0));
        let ctx = screen.ctx.clone();
        let id =
            crate::ui::settings::brokers::secret_block_id(broker.descriptor().id, credential.key);
        let mut step = |events: Vec<egui::Event>, state: &mut brokers::BrokersState| {
            settings_frame(&mut screen, &rig, state, events);
        };
        let typed = |state: &brokers::BrokersState| state.typed_for_test("coinbase", "private_key");

        // One by one, as a person types (focus is kept as long as the box stays).
        let mut state = brokers::BrokersState::default();
        state.open_for_test("coinbase");
        step(vec![], &mut state);
        for (index, ch) in secret.chars().enumerate() {
            if index == 0 {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            step(vec![egui::Event::Text(ch.to_string())], &mut state);
        }
        for _ in 0..10 {
            step(vec![], &mut state);
        }
        assert_eq!(
            typed(&state).as_deref(),
            Some(secret.as_str()),
            "every typed character reaches the form"
        );

        // And all at once.
        let mut state = brokers::BrokersState::default();
        state.open_for_test("coinbase");
        step(vec![], &mut state);
        ctx.memory_mut(|m| m.request_focus(id));
        step(vec![egui::Event::Paste(secret.clone())], &mut state);
        for _ in 0..10 {
            step(vec![], &mut state);
        }
        assert_eq!(
            typed(&state).as_deref(),
            Some(secret.as_str()),
            "the pasted secret reaches the form"
        );
    });
}

/// The header of a chart with live SELL and BUY pills and long prices: both pills are inside the
/// header and can be pressed, and the star stays by the title with the pills at the right end.
#[test]
fn the_live_pills_can_be_pressed_and_the_star_stays_by_the_title() {
    use crate::ui::chart::card::{ChartCard, ChartCardAction};
    use degenview_market_core::DataSource;

    let _restore = theme::RestoreDefaultTheme;
    let width = 520.0;
    let mut card = ChartCard::default();
    card.live.order_entry = Some(Ok(()));
    card.live.broker_name = "Coinbase".to_owned();
    card.live.bid = Some("74,380.32".to_owned());
    card.live.ask = Some("74,396.74".to_owned());
    let mut screen = Screen::new(Vec2::new(width, 60.0));

    // Presses at `x` along the header's middle and reports what the header said.
    let mut press = |x: f32| -> ChartCardAction {
        let at = egui::pos2(x, 22.0);
        let mut said = ChartCardAction::default();
        for (events, last) in [
            (
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                false,
            ),
            (
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                true,
            ),
        ] {
            let mut action = ChartCardAction::default();
            screen.run(events, |ui| {
                theme::sync(ui.ctx());
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        card.header(
                            ui,
                            "BTC-USD",
                            DataSource::Coinbase,
                            &[],
                            false,
                            false,
                            &[],
                            &mut action,
                            1,
                        );
                    });
            });
            if last {
                said = action;
            }
        }
        said
    };

    let (mut sell, mut buy, mut star) = (Vec::new(), Vec::new(), Vec::new());
    let mut x = 2.0;
    while x < width {
        let said = press(x);
        match said.live_trade {
            Some(degenview_brokers::Side::Sell) => sell.push(x),
            Some(degenview_brokers::Side::Buy) => buy.push(x),
            None => {}
        }
        if said.toggle_favorite {
            star.push(x);
        }
        x += 4.0;
    }
    assert!(!sell.is_empty(), "SELL can be pressed");
    assert!(!buy.is_empty(), "BUY can be pressed");
    assert!(!star.is_empty(), "the star can be pressed");
    let rightmost_star = star.iter().copied().fold(0.0, f32::max);
    let leftmost_pill = sell.iter().chain(&buy).copied().fold(f32::MAX, f32::min);
    assert!(
        rightmost_star < leftmost_pill,
        "the pills are right of the star: star ends {rightmost_star}, pills start {leftmost_pill}"
    );
    let rightmost_pill = sell.iter().chain(&buy).copied().fold(0.0, f32::max);
    assert!(
        rightmost_pill > width - 40.0,
        "the pills are at the right end, not at {rightmost_pill}"
    );
}

/// The sandbox connects from the Settings page with no key at all, shows its canned account, and
/// is a broker of its own beside the real ones.
#[test]
fn the_sandbox_connects_without_a_key_and_is_listed_beside_coinbase() {
    use degenview_brokers::coinbase::SANDBOX_ID;

    let rig = rig();
    let ids: Vec<_> = rig
        .host
        .brokers()
        .iter()
        .map(|b| b.descriptor().id)
        .collect();
    assert_eq!(
        ids,
        vec![
            ID,
            SANDBOX_ID,
            degenview_brokers::binance::ID,
            degenview_brokers::kraken::ID,
            degenview_brokers::okx::ID,
            degenview_brokers::bitvavo::ID,
            degenview_brokers::robinhood::ID,
            degenview_brokers::bitpanda::ID,
            degenview_brokers::bybit::ID,
            degenview_brokers::bingx::ID,
            degenview_brokers::bingx::perp::ID,
            degenview_brokers::bingx::perp::DEMO_ID,
            degenview_brokers::bitget::ID,
            degenview_brokers::bitget::DEMO_ID,
            degenview_brokers::hyperliquid::ID,
            degenview_brokers::hyperliquid::PERP_ID,
            degenview_brokers::hyperliquid::PERP_TESTNET_ID,
            degenview_brokers::hyperliquid::TESTNET_ID,
            degenview_brokers::alpaca::ID,
            degenview_brokers::alpaca::PAPER_ID
        ]
    );
    let sandbox = degenview_brokers::registry::by_id(SANDBOX_ID).expect("the sandbox");
    assert!(sandbox.descriptor().credential_fields.is_empty());

    let mut state = brokers::BrokersState::default();
    let mut screen = Screen::new(Vec2::new(600.0, 1200.0));
    state.connect_for_test(&rig.host, sandbox, &[]);
    wait_until("the sandbox never went live", || {
        frames(&mut screen, 1, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                brokers::body(ui, &mut state, &rig.hub);
            });
        });
        rig.host
            .snapshot(SANDBOX_ID)
            .is_some_and(|s| s.status == Status::Live)
    });
    let snapshot = rig.host.snapshot(SANDBOX_ID).expect("connected");
    assert_eq!(snapshot.status, Status::Live);
    assert!(snapshot.session.as_ref().unwrap().permissions.can_trade);
    assert!(
        rig.host.snapshot(ID).is_none(),
        "the real broker is untouched"
    );
}

/// The trading panel's top edge can be dragged to make it taller on every tab, whether the account
/// holds orders or nothing: a panel whose content is a footer short of the room it was given
/// shrinks back every frame and cannot be resized.
#[test]
fn the_trading_panel_can_be_resized_on_every_tab_with_and_without_orders() {
    let _restore = theme::RestoreDefaultTheme;
    let mut results = Vec::new();
    for (name, rig) in [("no orders", self::rig()), ("with orders", live_rig())] {
        if name == "no orders" {
            rig.host
                .adopt(ID, credentials(&generate_key_pem()))
                .wait()
                .unwrap();
            wait("live", || {
                rig.host
                    .snapshot(ID)
                    .is_some_and(|s| s.status == Status::Live)
            });
        }
        for tab in [
            BrokerTab::Orders,
            BrokerTab::History,
            BrokerTab::Fills,
            BrokerTab::Balances,
        ] {
            let mut screen = Screen::new(Vec2::new(1_100.0, 760.0));
            let mut state = BrokerPanelState::default();
            state.set_tab(tab);
            let height = std::cell::Cell::new(0.0_f32);
            let mut draw = |screen: &mut Screen, events: Vec<egui::Event>| {
                screen.run(events, |ui| {
                    theme::sync(ui.ctx());
                    let shown = egui::Panel::bottom(egui::Id::unique("resize-gallery"))
                        .resizable(true)
                        .default_size(340.0)
                        .min_size(280.0)
                        .frame(egui::Frame::new().fill(crate::ui::kit::window()))
                        .show(ui, |ui| {
                            draw(ui, &mut state, &rig.host);
                        });
                    height.set(shown.response.rect.height());
                });
            };
            for _ in 0..6 {
                draw(
                    &mut screen,
                    vec![egui::Event::PointerMoved(egui::pos2(600.0, 100.0))],
                );
                std::thread::sleep(Duration::from_millis(15));
            }
            let before = height.get();
            let edge = 760.0 - before;
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let start = egui::pos2(600.0, edge);
            draw(&mut screen, vec![egui::Event::PointerMoved(start)]);
            draw(&mut screen, vec![button(start, true)]);
            for step in 1..=8 {
                let at = egui::pos2(600.0, edge - 10.0 * step as f32);
                draw(&mut screen, vec![egui::Event::PointerMoved(at)]);
            }
            let end = egui::pos2(600.0, edge - 80.0);
            draw(&mut screen, vec![button(end, false)]);
            for _ in 0..3 {
                draw(&mut screen, vec![egui::Event::PointerMoved(end)]);
            }
            results.push((name, tab, before, height.get()));
        }
    }
    for (name, tab, before, after) in &results {
        assert!(
            *after > *before + 40.0,
            "{name} / {tab:?}: dragging the top edge up by 80 should make the panel taller: {before} -> {after} ({results:?})"
        );
    }
}

/// Text the panel draws that is data, not interface: a broker's name, an account and a ticker.
const PANEL_DATA: &[&str] = &["Coinbase", "Default portfolio", "BTC-USD"];

/// The same on the page, and the sandbox's own description: `degenview_brokers` writes it (its
/// descriptors are not ours to put through `tr!`), and it is the one English paragraph left.
const PAGE_DATA: &[&str] = &[
    "Coinbase",
    "Binance",
    "Kraken",
    "OKX",
    "Alpaca",
    "Alpaca Paper",
    "Bitvavo",
    "Robinhood",
    "Bitpanda Fusion",
    "Bybit",
    "BingX",
    "Bitget",
    "Bitget Demo",
    "Hyperliquid",
    "Hyperliquid Perps",
    "Hyperliquid Perps Testnet",
    "Hyperliquid Testnet",
    "Default portfolio",
    "Its answers are fixed examples",
    "Use it to try the order ticket",
    "There is nothing to create",
    "No key is used",
];

/// The Brokers page and the live panel in the pseudo-locale, in both themes: text without brackets
/// was never put through `tr!`, and a label that is cut shows its missing `]`. With
/// `DEGENVIEW_GALLERY_DIR` set the pictures are written out to look at.
#[test]
fn the_brokers_page_and_the_panel_draw_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::render_tests::gallery_dir;
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    with_locale(Locale::PSEUDO, || {
        for light in [false, true] {
            let suffix = if light { "light" } else { "dark" };
            let theme_pref = if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            };
            let mut state = BrokerPanelState::default();
            let mut screen = Screen::new(Vec2::new(1_100.0, 400.0));
            screen.ctx.set_theme(theme_pref);
            let output = show_panel(&mut screen, &mut state, &rig.host, 380.0);
            assert!(shapes(&output) > 0, "{suffix}: the panel drew nothing");
            let loose = crate::ui::trade::pseudo_text::untranslated(&output, PANEL_DATA);
            assert!(
                loose.is_empty(),
                "{suffix}: panel text not through tr!: {loose:?}"
            );
            if gallery_dir().is_some() {
                screen.save(&format!("live-panel-pseudo-{suffix}"), output);
            }

            let mut page_state = brokers::BrokersState::default();
            page_state.open_for_test("coinbase");
            page_state.open_for_test("coinbase-sandbox");
            let mut page = Screen::new(Vec2::new(620.0, 1_500.0));
            page.ctx.set_theme(theme_pref);
            let output = frames(&mut page, 3, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    brokers::body(ui, &mut page_state, &rig.hub);
                });
            });
            assert!(shapes(&output) > 0, "{suffix}: the page drew nothing");
            let loose = crate::ui::trade::pseudo_text::untranslated(&output, PAGE_DATA);
            assert!(
                loose.is_empty(),
                "{suffix}: page text not through tr!: {loose:?}"
            );
            if gallery_dir().is_some() {
                page.save(&format!("live-settings-pseudo-{suffix}"), output);
            }
        }
    });
}

/// The History tab reads finished orders once when it opens. An order that ends while it is open
/// (cancelled or filled at the broker) must reach it without the user switching filters, and one
/// that ended while another tab was shown must be there when the tab is opened again.
#[test]
fn history_follows_orders_that_finish_while_the_panel_is_open() {
    let _restore = theme::RestoreDefaultTheme;
    let rig = live_rig();
    let mut screen = Screen::new(Vec2::new(1_100.0, 420.0));
    let mut state = BrokerPanelState::default();
    state.set_tab(BrokerTab::History);
    wait("the first read of History", || {
        show_panel(&mut screen, &mut state, &rig.host, 380.0);
        state.history_loaded()
    });
    assert_eq!(state.history_len(), 0, "nothing has finished yet");

    let ids: Vec<_> = rig
        .host
        .snapshot(ID)
        .unwrap()
        .working_orders()
        .map(|v| v.order.id.as_str().to_owned())
        .collect();
    let working = |rig: &Rig| rig.host.snapshot(ID).unwrap().working_orders().count();
    rig.exchange.change_order(&ids[0], "CANCELLED", "0", true);
    wait("History to list the cancelled order", || {
        show_panel(&mut screen, &mut state, &rig.host, 380.0);
        state.history_len() == 1
    });

    // Another order ends while the Orders tab is shown: History has it when it is opened again.
    state.set_tab(BrokerTab::Orders);
    rig.exchange.change_order(&ids[1], "CANCELLED", "0", true);
    wait("the second order to end", || {
        show_panel(&mut screen, &mut state, &rig.host, 380.0);
        working(&rig) == 1
    });
    state.set_tab(BrokerTab::History);
    wait("History to list both", || {
        show_panel(&mut screen, &mut state, &rig.host, 380.0);
        state.history_len() == 2
    });
}
