//! What a person sees on the walk, for a person to look at.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use degenview_brokers::hyperliquid::fake::{ACCOUNT, API_WALLET_KEY};
use eframe::egui::{ThemePreference, Vec2, vec2};

use super::test_support::{ADDRESS_FIELD, KEY_FIELD, ORDER_QUESTION, PERPS, Page, Picture, Walk};
use crate::i18n::{Locale, with_locale};
use crate::ui::render_tests::gallery_dir;

const LANGUAGES: [&str; 2] = ["en", "ru"];

/// The walk goes on while the pictures are written: a question lasts only as long as the exchange's
/// answer it is about.
struct Album {
    desk: Option<Sender<(String, Picture)>>,
    writers: Vec<JoinHandle<()>>,
    /// Texts that did not fit, and in which picture: written beside the pictures.
    cut_short: Vec<String>,
}

impl Album {
    fn open() -> Self {
        let (desk, tray) = channel::<(String, Picture)>();
        let tray = Arc::new(Mutex::new(tray));
        let writers = (0..3)
            .map(|_| {
                let tray = Arc::clone(&tray);
                std::thread::spawn(move || {
                    loop {
                        let next = tray.lock().expect("the tray").recv();
                        let Ok((name, picture)) = next else { return };
                        picture.save(&name);
                    }
                })
            })
            .collect();
        Self {
            desk: Some(desk),
            writers,
            cut_short: Vec::new(),
        }
    }

    /// The window in front in both themes, wide and narrow, in one language.
    fn add_in(&mut self, walk: &mut Walk, step: &str, language: &str) {
        let sizes: [(&str, Vec2); 2] = match walk.app.page {
            Page::Tab => [
                ("wide", vec2(1500.0, 1000.0)),
                ("narrow", vec2(900.0, 1000.0)),
            ],
            Page::Settings => [
                ("wide", vec2(760.0, 2300.0)),
                ("narrow", vec2(480.0, 2300.0)),
            ],
        };
        let locale = Locale::from_tag(language).expect("a language of the app");
        with_locale(locale, || {
            for (look, theme) in [
                ("dark", ThemePreference::Dark),
                ("light", ThemePreference::Light),
            ] {
                for (width, size) in sizes {
                    let name = format!("hyperliquid-{step}-{look}-{width}-{language}");
                    let picture = walk.picture(size, theme);
                    let cut = picture.cut_short();
                    if !cut.is_empty() {
                        self.cut_short.push(format!("{name}: {cut:?}\n"));
                    }
                    let desk = self.desk.as_ref().expect("open");
                    desk.send((name, picture)).expect("a writer");
                }
            }
        });
    }

    fn add(&mut self, walk: &mut Walk, step: &str) {
        for language in LANGUAGES {
            self.add_in(walk, step, language);
        }
    }

    fn finish(mut self) {
        drop(self.desk.take());
        for writer in self.writers {
            writer.join().expect("every picture is written");
        }
        if let Some(folder) = gallery_dir() {
            let list = folder.join("hyperliquid-cut-short.txt");
            std::fs::write(list, self.cut_short.concat()).expect("the list is written");
        }
    }
}

/// The walk is made in English and each step drawn in both languages, so a text that was put into
/// words when something happened (a message under the button) is English in all of them. The notices
/// happen once in each language.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_a_walk_through_hyperliquid() {
    if gallery_dir().is_none() {
        return;
    }
    let mut album = Album::open();
    let mut walk = Walk::start("BTC");
    album.add(&mut walk, "01-first-run");
    walk.app.page = Page::Settings;
    walk.press(&format!("{PERPS}, collapsed"));
    walk.type_into(ADDRESS_FIELD, ACCOUNT);
    walk.type_secretly_into(KEY_FIELD, API_WALLET_KEY);
    album.add(&mut walk, "02-key-typed");
    walk.press("Connect");
    walk.see("Connected");
    album.add(&mut walk, "03-connected");
    walk.app.page = Page::Tab;

    walk.draft("Buy", "Market", "0.002", None);
    walk.can_press("Buy BTC");
    album.add(&mut walk, "04-order-sheet");
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    album.add(&mut walk, "05-order-question");
    walk.place();

    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.002"]);
    walk.protect("BTC", "Stop loss", "85000");
    walk.protect("BTC", "Take profit", "95000");
    walk.elsewhere("price BTC 91234");
    walk.see_row("BTC", &["LONG", "91234"]);
    album.add(&mut walk, "06-position");
    walk.press("Orders");
    walk.see("2 working");
    album.add(&mut walk, "07-orders");

    walk.press("Positions");
    walk.press_beside("BTC", "Close position");
    walk.press("50%");
    walk.see("Reduces the position");
    album.add(&mut walk, "08-close");
    walk.press("Review order");
    walk.see("Close this position?");
    album.add(&mut walk, "09-close-question");
    walk.press("Back");
    walk.press("Cancel");
    walk.press_beside("BTC", "Stop loss or take profit");
    walk.type_into("Trigger price", "88000");
    walk.can_press("Review order");
    album.add(&mut walk, "10-stop-loss");
    walk.press("Cancel");

    walk.press_beside("BTC", "Leverage and margin mode");
    walk.type_leverage("5");
    walk.press("Isolated");
    album.add(&mut walk, "11-leverage");
    walk.press("Review change");
    walk.see("Change the leverage?");
    album.add(&mut walk, "12-leverage-question");
    walk.press("Back");
    walk.press("Cancel");

    walk.exchange
        .rest
        .with_state(|state| state.miss_client_lookup = true);
    walk.elsewhere("lose answer");
    walk.draft("Sell", "Limit", "0.002", Some("95000"));
    walk.press("Reduce only");
    walk.see("the order opens one the other way");
    album.add(&mut walk, "13-reduce-only-off");
    walk.draft("Buy", "Market", "0.001", None);
    walk.press("Buy BTC");
    walk.press("Place order");
    walk.see("It may or may not have been placed.");
    walk.press("Orders");
    walk.see_row("BTC", &["0 / 0.001", "Unconfirmed"]);
    album.add(&mut walk, "14-unconfirmed");
    walk.exchange
        .rest
        .with_state(|state| state.miss_client_lookup = false);
    walk.see_no_more("Unconfirmed");

    walk.press("Positions");
    for language in LANGUAGES {
        if walk.rows("BTC").is_empty() {
            walk.open_position("Buy", "0.002", "BTC");
        }
        let before = walk.app.said.len();
        with_locale(Locale::from_tag(language).expect("a language"), || {
            walk.elsewhere("liquidate BTC");
            walk.until("the notice", |walk| {
                walk.app.said[before..].iter().any(|said| said.error)
            });
        });
        walk.app.repeat_last_notice();
        album.add_in(&mut walk, "15-liquidated", language);
        walk.see("No open positions");
    }
    album.finish();
}
