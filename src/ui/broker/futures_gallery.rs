//! A futures account on screen, drawn against the broker crate's fake BingX. The test always runs;
//! with `DEGENVIEW_GALLERY_DIR` set it also writes the pictures:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib futures_account_gallery`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use degenview_brokers::bingx::perp::{self, fake, fake::FakePerp};
use degenview_brokers::{MarketRef, MemorySecretStore, Status};
use eframe::egui::{self, Pos2, Rect, Vec2};

use crate::host::broker::{BrokerHost, store_journal, test_support};
use crate::model::broker::chart::Unavailable;
use crate::service::work_queue::wait_until;
use crate::store::Store;
use crate::trading::backend::TradingBackend;
use crate::trading::broker::backend::{BrokerBackend, chart_tag};
use crate::ui::broker::chart_trading::{BrokerCardState, position_lines};
use crate::ui::broker::panel::{self, BrokerPanelState};
use crate::ui::chart::card::PriceScale;
use crate::ui::render_tests::Screen;
use crate::ui::settings::brokers;
use crate::ui::theme;

fn frames(screen: &mut Screen, mut body: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut run = || {
        screen.run(Vec::new(), |ui| {
            theme::sync(ui.ctx());
            body(ui);
        })
    };
    for _ in 0..3 {
        run();
        std::thread::sleep(Duration::from_millis(15));
    }
    run()
}

#[test]
fn futures_account_gallery() {
    let _restore = theme::RestoreDefaultTheme;
    let exchange = FakePerp::start();
    let now = degenview_brokers::Clock::now_ms(&degenview_brokers::SystemClock);
    exchange.with_account(|account| {
        account.positions = vec![
            fake::position("BTC-USDT", "LONG", "0.0100", 72_123.401_139_2),
            fake::position("ETH-USDT", "SHORT", "-1.5", 0.0),
        ];
        // In one-way mode BingX need not say whether a stop only reduces.
        let mut not_said = fake::order(2, "STOP_MARKET", "NEW", "5000", now);
        for (field, value) in [
            ("symbol", "ETH-USDT"),
            ("side", "BUY"),
            ("positionSide", "BOTH"),
        ] {
            not_said[field] = value.into();
        }
        account.orders = vec![fake::order(1, "STOP_MARKET", "NEW", "85000", now), not_said];
    });
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let settings_store = store.clone();
    let host = BrokerHost::new(
        Arc::new(MemorySecretStore::default()),
        Arc::new(store_journal(store.clone())),
        Some(store.clone()),
        test_support::env_at(&exchange.server.url, exchange.stream.url.clone()),
        test_support::runtime,
    );
    host.adopt(perp::ID, fake::credentials()).wait().unwrap();
    wait_until("the futures account should be read", || {
        host.snapshot(perp::ID)
            .is_some_and(|s| s.status == Status::Live && s.positions_ms.is_some())
    });
    let broker = degenview_brokers::registry::by_id(perp::ID).expect("BingX futures");
    let backend = BrokerBackend::new(host.clone(), broker);
    let chart = MarketRef {
        source: "bingx".to_owned(),
        symbol: "BTCUSDT.P".to_owned(),
    };

    // Positions and their prices are shown; nothing that would change the account is offered.
    assert!(backend.holds_positions() && backend.read_only() && !backend.can_order());
    assert_eq!(backend.positions().map(|rows| rows.len()), Some(2));
    assert!(
        backend
            .orders()
            .iter()
            .all(|o| !o.can_cancel && !o.can_edit)
    );
    assert_eq!(
        backend.chart_unavailable(Some(&chart), false),
        Some(Unavailable::ReadOnly)
    );
    let lines = backend.chart_lines(&chart).expect("the market's lines");
    // The stop that closes the position held is its stop loss; without a position it is a stop.
    assert_eq!(
        lines.orders.iter().map(|o| o.tag).collect::<Vec<_>>(),
        ["SL"]
    );
    let snapshot = host.snapshot(perp::ID).expect("snapshot");
    let order = |market: &str| {
        let mut orders = snapshot.orders.iter().map(|view| &view.order);
        orders
            .find(|order| order.product.as_str() == market)
            .expect("listed")
    };
    assert_eq!(chart_tag(order("BTC-USDT"), &snapshot.positions), "SL");
    assert_eq!(chart_tag(order("BTC-USDT"), &[]), "STP");
    // Where the venue does not say, it is nowhere called a stop loss, and the position reads neither
    // as protected nor as if nothing waited.
    assert_eq!(chart_tag(order("ETH-USDT"), &snapshot.positions), "STP");
    assert!(
        backend
            .orders()
            .iter()
            .all(|row| !row.kind.contains("loss"))
    );
    let rows = backend.positions().expect("read");
    let stop_loss = |long: bool| {
        let row = rows.iter().find(|row| row.long == long).expect("a row");
        row.stop_loss.clone().expect("the orders are read")
    };
    assert!(!stop_loss(true).is_none() && stop_loss(true).unclear.is_empty());
    assert!(stop_loss(false).is_unclear());
    // The venue works the liquidation price out to more digits than the market's prices have.
    assert_eq!(
        lines.positions[0]
            .liquidation
            .as_ref()
            .map(|(_, text)| text.as_str()),
        Some("72,123.4")
    );
    let rows = backend.positions().expect("the positions");
    assert!(
        rows.iter()
            .any(|row| row.liquidation.as_deref() == Some("72,123.4"))
    );
    let positions: Vec<_> = lines
        .positions
        .into_iter()
        .flat_map(position_lines)
        .collect();
    assert_eq!(positions.len(), 2, "the entry and the liquidation price");

    // A second kind of money is stated beside the first, the larger one leading.
    let mut two = (*host.snapshot(perp::ID).expect("snapshot")).clone();
    let mut usdc = two.margin[0].clone();
    usdc.asset = "USDC".to_owned();
    usdc.equity = Some(degenview_brokers::Decimal::from(5_000));
    two.margin.push(usdc);
    let stats = crate::trading::broker::backend::margin_stats(&two);
    assert!(stats.hero.value.contains("USDC"), "{}", stats.hero.value);
    assert!(stats.cells.iter().any(|cell| cell.title == "USDT equity"));

    for (suffix, preference) in [
        ("dark", egui::ThemePreference::Dark),
        ("light", egui::ThemePreference::Light),
    ] {
        let mut screen = Screen::new(Vec2::new(1_100.0, 320.0));
        screen.ctx.set_theme(preference);
        egui_extras::install_image_loaders(&screen.ctx);
        let mut state = BrokerPanelState::default();
        let output = frames(&mut screen, |ui| {
            let stats = backend.stats();
            let bar = crate::ui::trade::panel_header::sample_bar(
                crate::model::broker::venue::TradingVenue::Broker(perp::ID),
                crate::trading::model::VenueKind::Live,
                "BingX Futures",
            );
            egui::CentralPanel::default().show(ui, |ui| {
                let context = panel::PanelContext {
                    confirm_single_cancel: true,
                };
                panel::ui(ui, &mut state, &backend, context, &bar, stats.as_ref());
            });
        });
        assert!(Screen::rect_of(&output, "Liquidation").is_some());
        assert!(Screen::rect_of(&output, "New order").is_none());
        screen.save(&format!("futures-positions-{suffix}"), output);

        let card = BrokerCardState {
            show_lines: true,
            positions: positions.clone(),
            ..BrokerCardState::default()
        };
        let mut plot_screen = Screen::new(Vec2::new(700.0, 400.0));
        plot_screen.ctx.set_theme(preference);
        let output = frames(&mut plot_screen, |ui| {
            let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(700.0, 400.0));
            let scale = PriceScale::linear(65_000.0, 100_000.0, 0.0, 400.0);
            card.paint_markers(ui.painter(), plot, &scale, ui.visuals().text_color());
        });
        plot_screen.save(&format!("futures-lines-{suffix}"), output);

        // The venue's card in Settings, with its setup steps.
        let paper = Arc::new(Mutex::new(crate::host::paper::PaperHost::load(
            settings_store.clone(),
        )));
        let hub = crate::host::trading::TradingHub::new(
            host.clone(),
            paper,
            Some(settings_store.clone()),
        );
        let mut page_state = brokers::BrokersState::default();
        page_state.open_for_test("bingx-perp-demo");
        let mut page = Screen::new(Vec2::new(620.0, 1_900.0));
        page.ctx.set_theme(preference);
        egui_extras::install_image_loaders(&page.ctx);
        let output = frames(&mut page, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                brokers::body(ui, &mut page_state, &hub);
            });
        });
        page.save(&format!("futures-settings-{suffix}"), output);
    }
}
