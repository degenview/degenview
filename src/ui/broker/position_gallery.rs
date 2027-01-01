//! Closing and protecting a position, and changing its leverage, against the broker crate's fake
//! exchange. The test always runs; with `DEGENVIEW_GALLERY_DIR` set it also writes the pictures:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib position_gallery`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use degenview_brokers::testing::conformance::Exchange;
use degenview_brokers::testing::margin_conformance::MarginExchange;
use degenview_brokers::{Decimal, MemorySecretStore, Status};
use eframe::egui::{self, Vec2};

use super::leverage_sheet::{self, LeverageSheet};
use super::position_sheet::{self, PositionSheet};
use crate::host::broker::{BrokerHost, store_journal, test_support};
use crate::service::work_queue::wait_until;
use crate::store::Store;
use crate::trading::backend::TradingBackend;
use crate::trading::broker::backend::BrokerBackend;
use crate::trading::position::{LeverageTerms, PositionAction};
use crate::ui::render_tests::Screen;
use crate::ui::theme;

/// Draws until `text` is on screen: what the venue is asked takes as long as it takes.
fn frames(
    screen: &mut Screen,
    text: &str,
    mut body: impl FnMut(&egui::Context),
) -> egui::FullOutput {
    let mut run = || {
        screen.run(Vec::new(), |ui| {
            theme::sync(ui.ctx());
            body(ui.ctx());
        })
    };
    let started = Instant::now();
    loop {
        let output = run();
        if Screen::rect_of(&output, text).is_some() {
            return run();
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "no {text:?} among {:?}",
            Screen::words(&output)
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn position_gallery() {
    let _restore = theme::RestoreDefaultTheme;
    let exchange = degenview_brokers::hyperliquid::fake::PerpExchange::start();
    exchange.set_position("0.3".parse().unwrap());
    let broker = exchange.broker();
    let id = broker.descriptor().id;
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let host = BrokerHost::new(
        Arc::new(MemorySecretStore::default()),
        Arc::new(store_journal(store.clone())),
        Some(store),
        test_support::env_at(exchange.0.rest.url(), exchange.0.stream.url.clone()),
        test_support::runtime,
    );
    host.adopt(id, exchange.credentials()).wait().unwrap();
    wait_until("the account should be read", || {
        host.snapshot(id)
            .is_some_and(|s| s.status == Status::Live && !s.positions.is_empty())
    });
    let backend = BrokerBackend::new(host.clone(), broker);
    let venue = backend.position_venue().expect("it takes orders");
    let row = backend.positions().expect("read").remove(0);
    let facts = venue.position(&row.product, true).expect("a long");
    assert_eq!(facts.size, "0.3".parse::<Decimal>().unwrap());
    assert!(venue.position(&row.product, false).is_none(), "no short");
    assert!(backend.info().kind != crate::trading::model::VenueKind::Live);

    for (suffix, preference) in [
        ("dark", egui::ThemePreference::Dark),
        ("light", egui::ThemePreference::Light),
    ] {
        for (name, action, price) in [
            ("close", PositionAction::CloseAtMarket, ""),
            ("protect", PositionAction::StopLoss, "85000"),
        ] {
            let mut screen = Screen::new(Vec2::new(620.0, 640.0));
            screen.ctx.set_theme(preference);
            egui_extras::install_image_loaders(&screen.ctx);
            let mut sheet = Some(PositionSheet::new(row.product.clone(), true, action));
            sheet.as_mut().unwrap().draft_mut().size_text = "0.1".to_owned();
            sheet.as_mut().unwrap().draft_mut().price_text = price.to_owned();
            let output = frames(&mut screen, "Reduces the position", |ctx| {
                position_sheet::show(ctx, &mut sheet, &backend);
            });
            assert!(!sheet.as_ref().expect("open").is_confirming());
            assert!(Screen::rect_of(&output, "20× · Cross").is_some());
            screen.save(&format!("position-{name}-{suffix}"), output);
        }
        let mut screen = Screen::new(Vec2::new(620.0, 480.0));
        screen.ctx.set_theme(preference);
        egui_extras::install_image_loaders(&screen.ctx);
        let mut sheet = LeverageSheet::open(row.product.clone(), row.market.clone(), &backend);
        let output = frames(&mut screen, "At most 40×", |ctx| {
            leverage_sheet::show(ctx, &mut sheet, &backend);
        });
        screen.save(&format!("position-leverage-{suffix}"), output);
    }
    assert_eq!(exchange.order_posts(), 0, "nothing is sent by looking");
    assert_eq!(exchange.leverage_requests(), 0);

    // A change of leverage is one request, and what is in force is read back.
    let binding = backend.binding();
    let to = LeverageTerms {
        leverage: 5,
        isolated: true,
    };
    let from = LeverageTerms {
        leverage: 20,
        isolated: false,
    };
    let mut change = venue.set_leverage(&row.product, from, to, &binding);
    wait_until("the leverage should change", || change.poll().is_some());
    assert_eq!(change.poll().cloned().unwrap().unwrap().now, to);
    assert_eq!(exchange.leverage_requests(), 1);
}
