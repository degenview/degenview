//! The Portfolio tab clicked through the way a person does: each test opens the page over a ledger
//! in memory and prices made up here, and looks at what reached the ledger and what is on screen.
//!
//! The portfolio is archived and selected. An archived portfolio is shown like any other, but its
//! value history is not rebuilt, so no test asks a venue for candles.

use super::bar::currency_choice;
use super::pages::PortfolioSection;
use super::*;
use crate::clock::now_ms;
use crate::model::portfolio::history::{DAY_MS, RebuiltHistory};
use crate::model::portfolio::{
    PortfolioAsset, PortfolioHoldingsSort, PortfolioSnapshot, PortfolioSource,
    PortfolioTransaction, PortfolioTransactionType,
};
use crate::service::fx::Conversion;
use crate::service::portfolio::quotes::{PortfolioFxRates, PortfolioQuoteFeed};
use crate::service::watchlist_quotes::{
    Config, QuoteProvider, Supply, WatchlistQuoteBook, WatchlistQuoteCoordinator,
};
use crate::store::{SharedStore, Store};
use crate::ui::chart::picker_kit::recents;
use crate::ui::kit::focus::testing::key;
use crate::ui::render_tests::{Clicker, gallery_dir};
use crate::ui::theme;
use degenview_market::error::ProviderError;
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Listing};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SIZE: Vec2 = vec2(1200.0, 1000.0);

/// What each market trades at now, and traded at a day ago.
const PRICES: [(&str, f64, f64); 3] = [
    ("BTCUSDT", 200.0, 190.0),
    ("ETHUSDT", 50.0, 52.0),
    ("KAVAUSDT", 4.0, 4.0),
];

struct MadeUpPrices;

impl QuoteProvider for MadeUpPrices {
    fn supply(&self, _: Listing) -> Supply {
        Supply::Polled
    }

    fn quotes(&self, _: Listing, asked: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
        let quotes = asked
            .iter()
            .filter_map(|request| {
                let symbol = request.symbol.as_str();
                let (_, price, before) = PRICES.iter().find(|(name, ..)| *name == symbol)?;
                Some((
                    symbol.to_owned(),
                    SourceQuote {
                        price: *price,
                        previous_day_price: Some(*before),
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        Ok(Outcome::from_quotes(quotes))
    }

    fn batch_size(&self, _: Listing) -> usize {
        usize::MAX
    }

    fn resolve_chain(&self, _: DataSource, _: &str) -> Option<String> {
        None
    }
}

/// Every currency is worth nine tenths of the next.
struct MadeUpRates;

impl PortfolioFxRates for MadeUpRates {
    fn conversion(
        &self,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        on: Option<i64>,
    ) -> Result<Conversion, String> {
        Ok(Conversion {
            rate: if from == to { 1.0 } else { 0.9 },
            observation_ms: on.unwrap_or(0),
            is_cached: false,
        })
    }

    fn conversions(
        &self,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        dates: &[i64],
    ) -> HashMap<i64, Result<Conversion, String>> {
        dates
            .iter()
            .map(|date| (*date, self.conversion(from, to, Some(*date))))
            .collect()
    }
}

/// The start of today, so a date on screen does not depend on the time of day.
fn today() -> i64 {
    now_ms().div_euclid(DAY_MS) * DAY_MS
}

fn transaction(
    id: u64,
    portfolio_id: u64,
    ticker: &str,
    name: &str,
    kind: PortfolioTransactionType,
    (quantity, price): (f64, f64),
) -> PortfolioTransaction {
    PortfolioTransaction {
        id,
        portfolio_id,
        asset: PortfolioAsset {
            key: format!("Binance:{ticker}USDT"),
            symbol: format!("{ticker}/USDT"),
            name: name.to_owned(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        },
        kind,
        quantity,
        price: Some(price),
        price_currency: PortfolioCurrency::Usd,
        fee: 0.0,
        fee_currency: PortfolioCurrency::Usd,
        timestamp: today() - (10 - id as i64) * 3 * DAY_MS,
        notes: String::new(),
        source: PortfolioSource::Manual,
        external_transaction_id: None,
        created_at: 0,
        updated_at: 0,
    }
}

/// Bought BTC and ETH, then sold some of the ETH.
fn ledger(portfolio_id: u64) -> [PortfolioTransaction; 3] {
    use PortfolioTransactionType::{Buy, Sell};
    [
        transaction(1, portfolio_id, "BTC", "Bitcoin", Buy, (5.0, 150.0)),
        transaction(2, portfolio_id, "ETH", "Ethereum", Buy, (2.0, 60.0)),
        transaction(3, portfolio_id, "ETH", "Ethereum", Sell, (0.5, 55.0)),
    ]
}

/// The open tab, its ledger, and the screen it is clicked on.
struct Page {
    clicker: Clicker,
    tab: PortfolioTab,
    host: PortfolioHost,
    portfolio: u64,
}

impl Page {
    /// The page over `store`, with nothing drawn yet.
    fn over(store: SharedStore, portfolio: u64) -> Self {
        let book = WatchlistQuoteBook::default();
        let coordinator = WatchlistQuoteCoordinator::with_provider(
            book.clone(),
            Arc::new(|| {}),
            Arc::new(MadeUpPrices),
            Config::default(),
        );
        let feed =
            PortfolioQuoteFeed::new(book, coordinator, Arc::new(MadeUpRates), Arc::new(|| {}));
        let clicker = Clicker::new(SIZE);
        egui_extras::install_image_loaders(&clicker.context());
        Self {
            clicker,
            tab: PortfolioTab::new(1, feed),
            host: PortfolioHost::load(store),
            portfolio,
        }
    }

    /// "Main", archived and selected, without transactions; the picker offers KAVA as recent.
    fn empty() -> Self {
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let mut list = Vec::new();
        recents::record_recent(
            &mut list,
            &SearchResult {
                etf: false,
                symbol: "KAVA/USDT".into(),
                full_symbol: "KAVAUSDT".into(),
                source: DataSource::Binance,
                price: None,
                event: None,
                base: None,
                quote: None,
                names: Default::default(),
            },
        );
        recents::store_recents(&store.lock().expect("store"), &list);
        let mut host = PortfolioHost::load(store.clone());
        let id = host
            .create_portfolio("Main", PortfolioCurrency::Usd)
            .expect("create");
        let mut main = host.snapshot().portfolios[0].clone();
        main.is_archived = true;
        host.update_portfolio(main).expect("archive");
        host.select(Some(id)).expect("select");
        let mut page = Self::over(store, id);
        page.settle();
        page
    }

    /// The same with the three transactions of [`ledger`], sixty days of history and live prices.
    fn open() -> Self {
        let mut page = Self::empty();
        for transaction in ledger(page.portfolio) {
            page.host.add_transaction(transaction).expect("add");
        }
        let snapshots = (0..60_i64)
            .map(|day| {
                let value = 900.0 + (day as f64 * 0.3).sin() * 90.0 + day as f64 * 2.0;
                PortfolioSnapshot {
                    portfolio_id: page.portfolio,
                    timestamp: today() - (59 - day) * DAY_MS,
                    value,
                    net_contributions: 850.0,
                    realized_pnl: 0.0,
                    unrealized_pnl: value - 850.0,
                    is_complete: true,
                }
            })
            .collect();
        page.host
            .store_history(
                RebuiltHistory {
                    portfolio_id: page.portfolio,
                    from: today() - 59 * DAY_MS,
                    through: now_ms(),
                    snapshots: Some(snapshots),
                    ..RebuiltHistory::default()
                },
                now_ms(),
            )
            .expect("history");
        page.until_shown("Live market value");
        page
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (tab, host) = (&mut self.tab, &mut self.host);
        self.clicker.frame(events, &mut |ui| tab.ui(ui, host));
    }

    /// Draws until an opened sheet stands still: it finds its height over its first frames.
    fn settle(&mut self) {
        for _ in 0..12 {
            self.frame(Vec::new());
        }
    }

    /// Draws until `text` is on screen: prices come from a worker.
    fn until_shown(&mut self, text: &str) {
        for _ in 0..1_000 {
            self.frame(Vec::new());
            if self.shows(text) {
                return self.settle();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{text:?} never came: {:?}", self.clicker.words());
    }

    fn shows(&self, text: &str) -> bool {
        self.clicker.words().iter().any(|word| word == text)
    }

    /// Clicks the widget a screen reader calls `name`.
    fn click(&mut self, name: &str) {
        let (tab, host) = (&mut self.tab, &mut self.host);
        self.clicker.click(name, &mut |ui| tab.ui(ui, host));
        self.settle();
    }

    fn click_at(&mut self, at: Pos2) {
        let (tab, host) = (&mut self.tab, &mut self.host);
        self.clicker.click_at(at, &mut |ui| tab.ui(ui, host));
        self.settle();
    }

    /// Where the topmost text reading `text` is: what lies over the page is painted after it.
    fn topmost(&self, text: &str) -> Pos2 {
        self.clicker
            .rects_of(text)
            .last()
            .unwrap_or_else(|| panic!("{text:?} is not in {:?}", self.clicker.words()))
            .center()
    }

    fn press(&mut self, text: &str) {
        self.click_at(self.topmost(text));
    }

    fn double_click(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false, true, false] {
            self.frame(vec![button(pressed)]);
        }
        self.settle();
    }

    /// Types `text` over what the focused field holds.
    fn type_over(&mut self, text: &str) {
        self.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        self.frame(vec![Event::Text(text.into())]);
        self.settle();
    }

    /// Scrolls what is under `at` to its end.
    fn scroll_down(&mut self, at: Pos2) {
        self.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        self.settle();
    }

    fn press_key(&mut self, pressed: Key) {
        self.frame(vec![key(pressed, Modifiers::NONE)]);
        self.settle();
    }

    fn transaction(&self, id: u64) -> Option<&PortfolioTransaction> {
        self.host
            .snapshot()
            .transactions
            .iter()
            .find(|transaction| transaction.id == id)
    }

    /// Has the ledger refuse a sale of more than is held.
    fn oversell(&mut self) {
        let sale = transaction(
            9,
            self.portfolio,
            "BTC",
            "Bitcoin",
            PortfolioTransactionType::Sell,
            (99.0, 150.0),
        );
        assert!(self.host.add_transaction(sale).is_err());
    }

    /// Chooses the recent KAVA in the open asset search.
    fn choose_kava(&mut self, action: &str) {
        self.click("KAVA/USDT");
        self.press(action);
        self.settle();
    }
}

const EDIT: &str = "Edit Transaction";
const NEW_SUBTITLE: &str = "Record a buy, sell or transfer of this asset.";

#[test]
fn a_first_transaction_is_added_from_the_empty_page() {
    let mut page = Page::empty();
    page.press("Add Transaction");
    assert!(page.shows("Add Asset"));
    page.choose_kava("Continue");
    assert!(page.shows(NEW_SUBTITLE) && !page.shows("Add Asset"));

    // The quantity has the keyboard; the price is the first of the two empty amounts.
    page.type_over("3");
    let price = page.clicker.rects_of("0.00")[0].center();
    page.click_at(price);
    page.type_over("2");
    page.press("Add Transaction");

    assert!(!page.shows(NEW_SUBTITLE), "the sheet closed");
    let [added] = page.host.snapshot().transactions.as_slice() else {
        panic!("one transaction");
    };
    assert_eq!(added.asset.key, "Binance:KAVAUSDT");
    assert_eq!(added.portfolio_id, page.portfolio);
    assert_eq!((added.quantity, added.price), (3.0, Some(2.0)));
}

#[test]
fn the_bars_add_button_opens_the_search_and_cancel_leaves_it() {
    let mut page = Page::open();
    page.click("Add a transaction");
    assert!(page.shows("Choose the asset this transaction is for."));
    page.press("Cancel");
    assert!(!page.shows("Choose the asset this transaction is for."));
    assert_eq!(page.host.snapshot().transactions.len(), 3);
}

#[test]
fn an_edit_the_ledger_refuses_stays_open_and_a_good_one_is_saved() {
    let mut page = Page::open();
    page.click("Transactions");
    let sell = page.clicker.rects_of("Sell")[0].center();
    page.double_click(sell);
    assert!(page.shows(EDIT));

    page.type_over("7");
    page.press("Save Changes");
    // The reason is the last thing in the form, under its summary.
    page.scroll_down(page.topmost("Notes"));
    assert!(page.shows("Transaction not saved"));
    assert!(page.host.last_error().is_none(), "no second alert over it");
    assert_eq!(page.transaction(3).expect("kept").quantity, 0.5);

    page.click_at(page.topmost("7"));
    page.type_over("1");
    assert!(!page.shows("Transaction not saved"), "typing clears it");
    page.press("Save Changes");
    assert!(!page.shows(EDIT));
    assert_eq!(page.transaction(3).expect("saved").quantity, 1.0);
}

#[test]
fn a_duplicate_is_a_transaction_of_its_own() {
    let mut page = Page::open();
    page.click("Transactions");
    page.click("Actions for BTC Buy");
    page.press("Duplicate");
    assert!(page.shows("Duplicate Transaction"));
    page.press("Add Transaction");
    let bought: Vec<u64> = page
        .host
        .snapshot()
        .transactions
        .iter()
        .filter(|transaction| transaction.asset.key == "Binance:BTCUSDT")
        .map(|transaction| transaction.id)
        .collect();
    assert_eq!(bought.len(), 2);
    assert_ne!(bought[0], bought[1]);
}

#[test]
fn deleting_a_transaction_asks_first() {
    let mut page = Page::open();
    page.click("Transactions");
    let sell = page.clicker.rects_of("Sell")[0].center();
    page.click_at(sell);
    page.press_key(Key::Delete);
    assert!(page.shows("Delete transaction?"));
    page.press("Cancel");
    assert!(!page.shows("Delete transaction?"));
    assert!(page.transaction(3).is_some());

    page.click("Actions for ETH Sell");
    page.press("Delete");
    assert!(page.shows("Delete transaction?"));
    page.press("Delete");
    assert!(!page.shows("Delete transaction?"));
    assert!(page.transaction(3).is_none());
    assert_eq!(page.host.snapshot().transactions.len(), 2);
}

#[test]
fn an_assets_sheet_stays_under_the_editor_it_opens() {
    let mut page = Page::open();
    page.click("Holdings");
    let row = page.clicker.rects_of("BTC")[0].center();
    page.double_click(row);
    assert!(page.shows("BTC Transactions"));

    page.double_click(page.topmost("Buy"));
    assert!(page.shows(EDIT) && page.shows("BTC Transactions"));
    page.type_over("6");
    page.press("Save Changes");
    assert!(!page.shows(EDIT) && page.shows("BTC Transactions"));
    assert_eq!(page.transaction(1).expect("saved").quantity, 6.0);

    page.press("Done");
    assert!(!page.shows("BTC Transactions"));
}

#[test]
fn an_asset_is_remapped_from_the_holdings() {
    let mut page = Page::open();
    page.click("Holdings");
    page.click("Actions for BTC");
    page.press("Remap Asset\u{2026}");
    assert!(page.shows("Remap BTC"));
    page.choose_kava("Use Asset");
    assert!(!page.shows("Remap BTC"));
    assert_eq!(
        page.transaction(1).expect("kept").asset.key,
        "Binance:KAVAUSDT"
    );
    assert_eq!(
        page.transaction(2).expect("kept").asset.key,
        "Binance:ETHUSDT"
    );
}

#[test]
fn a_header_click_is_remembered_by_the_portfolio() {
    let mut page = Page::open();
    page.click("Holdings");
    page.press("P&L");
    assert_eq!(
        page.host.snapshot().portfolios[0].sort,
        PortfolioHoldingsSort::ProfitLoss
    );
}

#[test]
fn a_top_holding_shows_its_own_transactions() {
    let mut page = Page::open();
    // The first is the allocation's legend, the second the row under "Top Holdings".
    let row = page.clicker.rects_of("ETH")[1].center();
    page.click_at(row);
    assert!(page.shows("Sell") && page.shows("Ethereum"));
    assert!(!page.shows("Bitcoin"), "only the asset that was clicked");
}

#[test]
fn a_portfolio_made_from_the_manage_sheet_returns_to_it() {
    let mut page = Page::open();
    page.click("Choose portfolio");
    page.press("Manage Portfolios\u{2026}");
    assert!(page.shows("Manage Portfolios"));
    page.press("New Portfolio\u{2026}");
    assert!(page.shows("New Portfolio"));
    page.type_over("Second");
    page.press("Create Portfolio");
    assert!(!page.shows("New Portfolio") && page.shows("Manage Portfolios"));
    let names: Vec<&str> = page
        .host
        .snapshot()
        .portfolios
        .iter()
        .map(|portfolio| portfolio.name.as_str())
        .collect();
    assert_eq!(names, ["Main", "Second"]);
    page.press("Done");
    assert!(!page.shows("Manage Portfolios"));
}

#[test]
fn the_first_portfolio_is_made_from_the_empty_page() {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    let mut page = Page::over(store, 0);
    page.settle();
    page.press("Create Portfolio");
    assert!(page.shows("New Portfolio"));
    page.type_over("Savings");
    page.press("Create Portfolio");
    assert!(!page.shows("New Portfolio"));
    assert_eq!(page.host.snapshot().portfolios[0].name, "Savings");
}

#[test]
fn the_currency_and_privacy_are_written_down() {
    let mut page = Page::open();
    page.click("Reporting currency");
    page.press(&currency_choice(PortfolioCurrency::Eur));
    assert_eq!(
        page.host.reporting_currency_for(Some(page.portfolio)),
        PortfolioCurrency::Eur
    );
    page.until_shown("Live market value");
    page.click("Hide portfolio values");
    assert!(page.host.privacy_mode());
    assert!(page.shows("Values hidden"));
    page.click("Reveal portfolio values");
    assert!(!page.host.privacy_mode());
}

#[test]
fn a_refused_change_is_told_in_an_alert() {
    let mut page = Page::open();
    page.oversell();
    let message = page.host.last_error().expect("an error").to_string();
    page.settle();
    assert!(page.shows(&message));
    page.press("OK");
    assert!(!page.shows(&message));
    assert!(page.host.last_error().is_none());
}

/// A ledger that sells what was never bought, as a damaged store could hold.
fn unreplayable() -> Page {
    let mut page = Page::open();
    let mut snapshot = page.host.snapshot().clone();
    snapshot
        .transactions
        .retain(|transaction| transaction.id == 3);
    page.host
        .store()
        .lock()
        .expect("store")
        .save_portfolio_ledger(&snapshot)
        .expect("save");
    page.host.reload();
    page.settle();
    page
}

#[test]
fn a_ledger_that_cannot_be_valued_says_so_and_can_still_be_mended() {
    let blocked = "These Transactions Can't Be Valued";
    let mut page = unreplayable();
    assert!(page.shows(blocked));
    page.click("Statistics");
    assert!(page.shows(blocked));
    page.click("Transactions");
    assert!(!page.shows(blocked));
    page.double_click(page.topmost("Sell"));
    assert!(page.shows(EDIT));
}

/// Draws `page` in both themes as `name`, after `steps`.
fn pictures(name: &str, make: fn() -> Page, steps: impl Fn(&mut Page)) {
    let _theme = theme::RestoreDefaultTheme;
    for (theme_name, app_theme) in [
        ("dark", theme::AppTheme::Dark),
        ("light", theme::AppTheme::Light),
    ] {
        let mut page = make();
        theme::apply(&page.clicker.context(), app_theme);
        steps(&mut page);
        // Entrances and cursors have come to rest.
        for _ in 0..12 {
            page.frame(Vec::new());
        }
        let (tab, host) = (&mut page.tab, &mut page.host);
        page.clicker
            .save(&format!("portfolio-tab-{name}-{theme_name}"), &mut |ui| {
                tab.ui(ui, host)
            });
    }
}

/// Pictures of the whole tab. Run by hand:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib portfolio_gallery -- --ignored`.
#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_tab() {
    if gallery_dir().is_none() {
        return;
    }
    let none = || {
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        let mut page = Page::over(store, 0);
        page.settle();
        page
    };
    pictures("no-portfolios", none, |_| {});
    pictures("create", none, |page| page.press("Create Portfolio"));
    for section in PortfolioSection::ALL {
        let name = section.label().to_lowercase();
        pictures(&format!("empty-{name}"), Page::empty, |page| {
            page.click(section.label());
        });
        pictures(&name, Page::open, |page| page.click(section.label()));
        pictures(&format!("{name}-private"), Page::open, |page| {
            page.click("Hide portfolio values");
            page.click(section.label());
        });
        pictures(&format!("{name}-blocked"), unreplayable, |page| {
            page.click(section.label());
        });
    }
    pictures("euros", Page::open, |page| {
        page.click("Reporting currency");
        page.press(&currency_choice(PortfolioCurrency::Eur));
        page.until_shown("Live market value");
    });
    pictures("search", Page::open, |page| page.click("Add a transaction"));
    pictures("detail", Page::open, |page| {
        page.click("Holdings");
        page.double_click(page.clicker.rects_of("BTC")[0].center());
    });
    pictures("detail-editor", Page::open, |page| {
        page.click("Holdings");
        page.double_click(page.clicker.rects_of("BTC")[0].center());
        page.double_click(page.topmost("Buy"));
    });
    pictures("remap", Page::open, |page| {
        page.click("Holdings");
        page.click("Actions for BTC");
        page.press("Remap Asset\u{2026}");
    });
    pictures("delete", Page::open, |page| {
        page.click("Transactions");
        page.click("Actions for ETH Sell");
        page.press("Delete");
    });
    pictures("manage-create", Page::open, |page| {
        page.click("Choose portfolio");
        page.press("Manage Portfolios\u{2026}");
        page.press("New Portfolio\u{2026}");
    });
    pictures("error", Page::open, |page| {
        page.oversell();
    });
}
